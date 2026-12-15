//! file-lab: spike 1 part 2 (docs/spikes/01-vaultdb-server-store.md).
//!
//! `serve` stands in for Sideband's file routes, in front of VaultDB:
//! - `GET`/`HEAD /files/<path>` relays to VaultDB with the token, passing `rev`, `size`,
//!   `Range`, `If-Range` and `If-None-Match`, and streams the bytes back.
//! - `/uploads` is Sideband's own tus endpoint. Sideband picks the vault path itself
//!   (`Channels/<ch>/Documents/<draft>/<file>`), refuses more than 4 GiB before forwarding
//!   (D7), remembers who owns each upload, and relays the pieces to VaultDB's `/uploads`.
//! - `/web/` serves the browser test page, `/vendor/` tus-js-client.
//!
//! `delay` is a TCP forwarder that adds latency (and optionally a bandwidth cap), standing in
//! for VaultDB on another computer (D5).

use std::collections::HashMap;
use std::io::Write;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Context;
use axum::Router;
use axum::body::Body;
use axum::extract::{DefaultBodyLimit, Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Redirect, Response};
use axum::routing::{any, get};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use clap::{Parser, Subcommand};
use futures_util::StreamExt;
use serde_json::{Value, json};
use store_lab::publish::check_name;
use store_lab::vaultdb::{MAX_UPLOAD, TokenSource, VaultDb};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tower_http::services::ServeDir;

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Sideband's file routes in front of VaultDB.
    Serve {
        #[arg(long, default_value = "127.0.0.1:8802")]
        listen: String,
        /// VaultDB's URL (PLAN.md §2.4).
        #[arg(long, default_value = "http://127.0.0.1:8765", env = "STORE_LAB_URL")]
        url: String,
        #[arg(long, env = "STORE_LAB_TOKEN_FILE", conflicts_with = "token_cmd")]
        token_file: Option<PathBuf>,
        #[arg(long, env = "STORE_LAB_TOKEN_CMD")]
        token_cmd: Option<String>,
        /// Upload ownership (Sideband's state, never in the vault).
        #[arg(long, default_value = "file-lab.sqlite")]
        state: PathBuf,
        /// Lab only: the user when a request has no `X-Sideband-User` (no auth layer here).
        #[arg(long)]
        dev_user: Option<String>,
        /// One JSON line per request.
        #[arg(long, default_value = "file-lab.log")]
        log: PathBuf,
        /// The test page.
        #[arg(long, default_value = "tools/file-lab/web")]
        web: PathBuf,
        /// tus-js-client's `dist` folder.
        #[arg(long)]
        vendor: Option<PathBuf>,
    },
    /// Forward TCP with added delay: VaultDB "on another computer".
    Delay {
        #[arg(long)]
        listen: String,
        #[arg(long)]
        to: String,
        /// Round-trip time to add, in milliseconds (half each way; one more RTT on connect).
        #[arg(long)]
        rtt_ms: f64,
        /// Bandwidth cap each way, in Mbit/s.
        #[arg(long)]
        mbit: Option<f64>,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Serve {
            listen,
            url,
            token_file,
            token_cmd,
            state,
            dev_user,
            log,
            web,
            vendor,
        } => {
            let source = match (token_file, token_cmd) {
                (Some(f), _) => TokenSource::File(f),
                (None, Some(c)) => TokenSource::Command(c),
                _ => anyhow::bail!("give --token-file or --token-cmd"),
            };
            if let Some(u) = &dev_user {
                check_name("user", u)?;
                eprintln!("file-lab: LAB ONLY: requests without X-Sideband-User act as {u:?}");
            }
            let db = VaultDb::connect(&url, source).await?;
            let conn = rusqlite::Connection::open(&state)?;
            conn.execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL;
                 CREATE TABLE IF NOT EXISTS uploads(
                   id TEXT PRIMARY KEY, user TEXT NOT NULL, path TEXT NOT NULL,
                   length INTEGER NOT NULL, created TEXT NOT NULL, revision TEXT);",
            )?;
            let app = Arc::new(App {
                db,
                uploads: Mutex::new(conn),
                dev_user,
                log: Mutex::new(
                    std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&log)?,
                ),
            });
            let mut router = Router::new()
                .route("/", get(|| async { Redirect::to("/web/index.html") }))
                .route("/files/{*path}", any(files))
                .route("/uploads", any(uploads))
                .route("/uploads/{id}", any(upload_item))
                .nest_service("/web", ServeDir::new(web));
            if let Some(v) = vendor {
                router = router.nest_service("/vendor", ServeDir::new(v));
            }
            let router = router
                .layer(DefaultBodyLimit::disable())
                .with_state(app.clone());
            let l = tokio::net::TcpListener::bind(&listen).await?;
            eprintln!(
                "file-lab: serving on http://{listen}, VaultDB {url} (API {})",
                app.db.version
            );
            axum::serve(l, router).await?;
            Ok(())
        }
        Cmd::Delay {
            listen,
            to,
            rtt_ms,
            mbit,
        } => delay(listen, to, rtt_ms, mbit).await,
    }
}

struct App {
    db: VaultDb,
    uploads: Mutex<rusqlite::Connection>,
    dev_user: Option<String>,
    log: Mutex<std::fs::File>,
}

impl App {
    fn log(&self, mut v: Value) {
        v["t"] = json!(chrono::Local::now().format("%H:%M:%S%.3f").to_string());
        let mut f = self.log.lock().unwrap();
        let _ = writeln!(f, "{v}");
    }

    /// D3: the auth layer in front sets `X-Sideband-User`; believe it, check its form.
    #[allow(clippy::result_large_err)]
    fn user(&self, h: &HeaderMap) -> Result<String, Response> {
        let u = match h.get("x-sideband-user") {
            Some(v) => Some(
                v.to_str()
                    .map_err(|_| err(400, "bad", "bad user"))?
                    .to_string(),
            ),
            None => self.dev_user.clone(),
        };
        match u {
            Some(u) if check_name("user", &u).is_ok() => Ok(u),
            Some(_) => Err(err(400, "bad_request", "bad user name")),
            None => Err(err(401, "unauthenticated", "no X-Sideband-User")),
        }
    }
}

fn err(status: u16, kind: &str, message: &str) -> Response {
    let mut r = (
        StatusCode::from_u16(status).unwrap(),
        axum::Json(json!({ "error": { "kind": kind, "message": message } })),
    )
        .into_response();
    r.headers_mut()
        .insert("tus-resumable", HeaderValue::from_static("1.0.0"));
    r
}

/// Headers a file response may carry back to the browser. Nothing else of VaultDB's passes.
const FILE_HEADERS: &[&str] = &[
    "content-type",
    "content-length",
    "content-range",
    "accept-ranges",
    "etag",
    "cache-control",
    "last-modified",
    "content-disposition",
    "content-security-policy",
    "x-content-type-options",
    "referrer-policy",
    "x-vaultdb-revision",
    "x-vaultdb-scaled",
];
const FILE_REQUEST_HEADERS: &[&str] = &["range", "if-range", "if-none-match"];
const TUS_HEADERS: &[&str] = &[
    "upload-offset",
    "upload-length",
    "upload-expires",
    "cache-control",
    "content-type",
    "etag",
    "x-vaultdb-revision",
];

fn copy_headers(from: &HeaderMap, names: &[&'static str]) -> HeaderMap {
    let mut out = HeaderMap::new();
    for n in names {
        for v in from.get_all(*n) {
            out.append(HeaderName::from_static(n), v.clone());
        }
    }
    out
}

/// Logs one request when the last reference goes: after the body was sent, or when the
/// connection went away (`aborted`).
struct Entry {
    app: Arc<App>,
    v: Mutex<Value>,
    start: Instant,
    bytes: AtomicU64,
    done: std::sync::atomic::AtomicBool,
}

impl Entry {
    fn new(app: &Arc<App>, v: Value) -> Arc<Entry> {
        Arc::new(Entry {
            app: app.clone(),
            v: Mutex::new(v),
            start: Instant::now(),
            bytes: AtomicU64::new(0),
            done: Default::default(),
        })
    }
    fn set(&self, k: &str, x: Value) {
        self.v.lock().unwrap()[k] = x;
    }
    fn ms(&self) -> f64 {
        (self.start.elapsed().as_secs_f64() * 1e4).round() / 10.0
    }
}

impl Drop for Entry {
    fn drop(&mut self) {
        let mut v = self.v.lock().unwrap().take();
        v["ms"] = json!(self.ms());
        v["bytes"] = json!(self.bytes.load(Ordering::Relaxed));
        let expected = v["content_length"].as_u64();
        let complete = expected.is_some_and(|n| self.bytes.load(Ordering::Relaxed) >= n);
        if !self.done.load(Ordering::Relaxed) && !complete {
            v["aborted"] = json!(true);
        }
        self.app.log(v);
    }
}

/// Stream a body through, counting bytes into `e`; `e` is done when the stream ends.
fn counted<S, B, E>(s: S, e: Arc<Entry>) -> impl futures_util::Stream<Item = Result<B, E>>
where
    S: futures_util::Stream<Item = Result<B, E>>,
    B: AsRef<[u8]>,
{
    let e2 = e.clone();
    s.map(move |r| {
        if let Ok(b) = &r {
            e.bytes
                .fetch_add(b.as_ref().len() as u64, Ordering::Relaxed);
        }
        r
    })
    .chain(futures_util::stream::poll_fn(move |_| {
        e2.done.store(true, Ordering::Relaxed);
        std::task::Poll::Ready(None)
    }))
}

async fn files(
    State(app): State<Arc<App>>,
    method: Method,
    Path(path): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Response {
    let user = match app.user(&h) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if method != Method::GET && method != Method::HEAD {
        return err(405, "bad_request", "GET or HEAD");
    }
    let mut url = app.db.file_url(&path);
    let mut pairs = vec![];
    if let Some(r) = q.get("rev") {
        if !r.bytes().all(|c| c.is_ascii_alphanumeric() || c == b':') {
            return err(400, "bad_request", "bad rev");
        }
        pairs.push(("rev", r.clone()));
    }
    if let Some(s) = q.get("size") {
        if s.parse::<u32>().is_err() {
            return err(400, "bad_request", "bad size");
        }
        pairs.push(("size", s.clone()));
    }
    if !pairs.is_empty() {
        url.query_pairs_mut().extend_pairs(pairs.iter());
    }
    let fwd = copy_headers(&h, FILE_REQUEST_HEADERS);
    let e = Entry::new(
        &app,
        json!({ "op": method.as_str(), "user": user, "path": path, "q": q,
                "range": fwd.get("range").and_then(|v| v.to_str().ok()) }),
    );
    let resp = app
        .db
        .send_authed(|t| {
            app.db
                .http()
                .request(method.clone(), url.clone())
                .bearer_auth(t)
                .headers(fwd.clone())
        })
        .await;
    let resp = match resp {
        Ok(r) => r,
        Err(x) => {
            e.set("error", json!(x.to_string()));
            e.done.store(true, Ordering::Relaxed);
            return err(502, "unavailable", "VaultDB unreachable");
        }
    };
    e.set("status", json!(resp.status().as_u16()));
    e.set("ttfb_ms", json!(e.ms()));
    // hyper stops polling once Content-Length bytes are out: completeness is judged by count.
    e.set(
        "content_length",
        json!(
            resp.headers().get(header::CONTENT_LENGTH).and_then(|v| v
                .to_str()
                .ok()?
                .parse::<u64>()
                .ok())
        ),
    );
    if method == Method::HEAD {
        e.done.store(true, Ordering::Relaxed);
    }
    let out = copy_headers(resp.headers(), FILE_HEADERS);
    let status = resp.status();
    let body = Body::from_stream(counted(resp.bytes_stream(), e));
    (status, out, body).into_response()
}

fn tus_resumable(h: &HeaderMap) -> bool {
    h.get("tus-resumable").and_then(|v| v.to_str().ok()) == Some("1.0.0")
}

/// `key base64,key base64` (tus `Upload-Metadata`).
fn parse_metadata(h: &HeaderMap) -> HashMap<String, String> {
    let raw = h
        .get("upload-metadata")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    raw.split(',')
        .filter_map(|pair| {
            let mut it = pair.trim().splitn(2, ' ');
            let k = it.next()?.to_string();
            let v = it.next().unwrap_or("");
            let v = String::from_utf8(B64.decode(v).ok()?).ok()?;
            Some((k, v))
        })
        .collect()
}

fn header_u64(h: &HeaderMap, n: &str) -> Option<u64> {
    h.get(n)?.to_str().ok()?.parse().ok()
}

/// Sideband's own `/uploads`: `OPTIONS` answered here; `POST` creates an upload in VaultDB at
/// a path Sideband chooses.
async fn uploads(
    State(app): State<Arc<App>>,
    method: Method,
    h: HeaderMap,
    body: Body,
) -> Response {
    if method == Method::OPTIONS {
        let mut out = HeaderMap::new();
        for (k, v) in [
            ("tus-resumable", "1.0.0".to_string()),
            ("tus-version", "1.0.0".into()),
            (
                "tus-extension",
                "creation,creation-with-upload,termination,expiration".into(),
            ),
            ("tus-max-size", MAX_UPLOAD.to_string()),
        ] {
            out.insert(k, HeaderValue::from_str(&v).unwrap());
        }
        return (StatusCode::NO_CONTENT, out).into_response();
    }
    if method != Method::POST {
        return err(405, "bad_request", "POST or OPTIONS");
    }
    let user = match app.user(&h) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if !tus_resumable(&h) {
        return err(412, "bad_request", "Tus-Resumable 1.0.0 required");
    }
    if h.contains_key("upload-defer-length") {
        return err(400, "bad_request", "Upload-Defer-Length is not supported");
    }
    let Some(len) = header_u64(&h, "upload-length") else {
        return err(400, "bad_request", "Upload-Length required");
    };
    let e = Entry::new(
        &app,
        json!({ "op": "tus-create", "user": user, "length": len }),
    );
    if len > MAX_UPLOAD {
        // D7: final. Nothing is forwarded.
        e.set("status", json!(413));
        e.done.store(true, Ordering::Relaxed);
        return err(413, "too_large", "file too large: the limit is 4 GiB");
    }
    let meta = parse_metadata(&h);
    let (Some(ch), Some(draft), Some(name)) =
        (meta.get("channel"), meta.get("draft"), meta.get("filename"))
    else {
        return err(
            400,
            "bad_request",
            "metadata channel, draft, filename required",
        );
    };
    if check_name("channel", ch).is_err()
        || check_name("file", name).is_err()
        || ulid::Ulid::from_string(draft).is_err()
        || name.to_ascii_lowercase().ends_with(".md")
    {
        return err(400, "bad_request", "bad channel, draft or file name");
    }
    // The real server also checks that the draft exists and belongs to `user`.
    let path = format!("Channels/{ch}/Documents/{draft}/{name}");
    e.set("path", json!(path));
    let token = app.db.token().await;
    let mut r = app
        .db
        .http()
        .post(app.db.url("uploads"))
        .bearer_auth(token)
        .header("tus-resumable", "1.0.0")
        .header("upload-length", len)
        .header("upload-metadata", format!("path {}", B64.encode(&path)));
    let with_data = h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok())
        == Some("application/offset+octet-stream");
    if with_data {
        r = r.headers(copy_headers(&h, &["content-type", "content-length"]));
        r = r.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    let resp = match r.send().await {
        Ok(r) => r,
        Err(x) => {
            e.set("error", json!(x.to_string()));
            e.done.store(true, Ordering::Relaxed);
            return err(502, "unavailable", "VaultDB unreachable");
        }
    };
    relay_tus(&app, resp, &e, |app, resp| {
        // Sideband's id for the upload is VaultDB's.
        let loc = resp.headers().get(header::LOCATION)?.to_str().ok()?;
        let id = loc.split('?').next()?.rsplit('/').next()?.to_string();
        if !valid_id(&id) {
            return None;
        }
        app.uploads
            .lock()
            .unwrap()
            .execute(
                "INSERT INTO uploads(id, user, path, length, created) VALUES (?1, ?2, ?3, ?4, ?5)",
                rusqlite::params![id, user, path, len as i64, chrono::Utc::now().to_rfc3339()],
            )
            .ok()?;
        e.set("id", json!(id));
        Some(id)
    })
    .await
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// `HEAD`, `PATCH`, `DELETE`, `GET` of one upload, only by its owner.
async fn upload_item(
    State(app): State<Arc<App>>,
    method: Method,
    Path(id): Path<String>,
    h: HeaderMap,
    body: Body,
) -> Response {
    let user = match app.user(&h) {
        Ok(u) => u,
        Err(r) => return r,
    };
    if !valid_id(&id) {
        return err(404, "not_found", "no such upload");
    }
    let owner: Option<String> = app
        .uploads
        .lock()
        .unwrap()
        .query_row("SELECT user FROM uploads WHERE id = ?1", [&id], |r| {
            r.get(0)
        })
        .ok();
    if owner.as_deref() != Some(user.as_str()) {
        return err(404, "not_found", "no such upload");
    }
    if method != Method::GET && !tus_resumable(&h) {
        return err(412, "bad_request", "Tus-Resumable 1.0.0 required");
    }
    let e = Entry::new(
        &app,
        json!({ "op": format!("tus-{}", method.as_str().to_lowercase()), "user": user, "id": id,
                "offset": header_u64(&h, "upload-offset"),
                "length": header_u64(&h, "content-length") }),
    );
    let token = app.db.token().await;
    let mut r = app
        .db
        .http()
        .request(method.clone(), app.db.url(&format!("uploads/{id}")))
        .bearer_auth(token)
        .header("tus-resumable", "1.0.0");
    if method == Method::PATCH {
        r = r
            .headers(copy_headers(
                &h,
                &["upload-offset", "content-type", "content-length"],
            ))
            .body(reqwest::Body::wrap_stream(counted(
                body.into_data_stream(),
                e.clone(),
            )));
    }
    let resp = match r.send().await {
        Ok(r) => r,
        Err(x) => {
            e.set("error", json!(x.to_string()));
            e.done.store(true, Ordering::Relaxed);
            return err(502, "unavailable", "VaultDB unreachable");
        }
    };
    relay_tus(&app, resp, &e, |app, resp| {
        let rev = resp.headers().get("x-vaultdb-revision")?.to_str().ok()?;
        app.uploads
            .lock()
            .unwrap()
            .execute(
                "UPDATE uploads SET revision = ?1 WHERE id = ?2",
                rusqlite::params![rev, id],
            )
            .ok()?;
        e.set("committed", json!(rev));
        Some(id.clone())
    })
    .await
}

/// Pass a tus answer back: status, the tus headers, and the body (errors and `GET` are JSON).
/// On success, `on_ok` records what Sideband needs. A 401 means the token was rotated: read it
/// again and answer 503, which tus clients retry.
async fn relay_tus(
    app: &Arc<App>,
    resp: reqwest::Response,
    e: &Arc<Entry>,
    on_ok: impl FnOnce(&Arc<App>, &reqwest::Response) -> Option<String>,
) -> Response {
    let status = resp.status();
    e.set("status", json!(status.as_u16()));
    if status == StatusCode::UNAUTHORIZED {
        let _ = app.db.refresh_token().await;
        e.done.store(true, Ordering::Relaxed);
        return err(503, "busy", "try again");
    }
    let mut out = copy_headers(resp.headers(), TUS_HEADERS);
    out.insert("tus-resumable", HeaderValue::from_static("1.0.0"));
    if let Some(off) = resp.headers().get("upload-offset") {
        e.set("new_offset", json!(off.to_str().ok()));
    }
    if status.is_success()
        && let Some(id) = on_ok(app, &resp)
        && resp.headers().contains_key(header::LOCATION)
    {
        out.insert(
            header::LOCATION,
            HeaderValue::from_str(&format!("/uploads/{id}")).unwrap(),
        );
    }
    let body = resp.bytes().await.unwrap_or_default();
    e.done.store(true, Ordering::Relaxed);
    (status, out, body).into_response()
}

/// A forwarder that adds `rtt_ms` (half each way, plus one RTT before connecting) and an
/// optional bandwidth cap: VaultDB on another computer, reached through the network (D5).
async fn delay(listen: String, to: String, rtt_ms: f64, mbit: Option<f64>) -> anyhow::Result<()> {
    let l = tokio::net::TcpListener::bind(&listen)
        .await
        .with_context(|| listen.clone())?;
    let one_way = Duration::from_secs_f64(rtt_ms / 2000.0);
    eprintln!("delay: {listen} -> {to}, rtt {rtt_ms} ms, cap {mbit:?} Mbit/s");
    let mut n = 0u64;
    loop {
        let (c, _) = l.accept().await?;
        n += 1;
        eprintln!("delay: connection {n}");
        let to = to.clone();
        tokio::spawn(async move {
            tokio::time::sleep(one_way * 2).await;
            let Ok(u) = tokio::net::TcpStream::connect(&to).await else {
                return;
            };
            let _ = c.set_nodelay(true);
            let _ = u.set_nodelay(true);
            let (cr, cw) = c.into_split();
            let (ur, uw) = u.into_split();
            let t0 = tokio::time::Instant::now();
            tokio::join!(
                pump(cr, uw, one_way, mbit, (n, ">", t0)),
                pump(ur, cw, one_way, mbit, (n, "<", t0))
            );
        });
    }
}

async fn pump(
    mut r: tokio::net::tcp::OwnedReadHalf,
    mut w: tokio::net::tcp::OwnedWriteHalf,
    one_way: Duration,
    mbit: Option<f64>,
    trace: (u64, &'static str, tokio::time::Instant),
) {
    let tracing = std::env::var_os("DELAY_TRACE").is_some();
    let (tx, mut rx) = tokio::sync::mpsc::channel::<(tokio::time::Instant, Vec<u8>)>(512);
    let reader = async move {
        let mut buf = vec![0u8; 64 * 1024];
        while let Ok(n) = r.read(&mut buf).await {
            if tracing {
                let ms = trace.2.elapsed().as_secs_f64() * 1e3;
                eprintln!("delay: conn {} {} {n} B at {ms:.1} ms", trace.0, trace.1);
            }
            if n == 0
                || tx
                    .send((tokio::time::Instant::now() + one_way, buf[..n].to_vec()))
                    .await
                    .is_err()
            {
                break;
            }
        }
    };
    let writer = async move {
        let mut free = tokio::time::Instant::now();
        while let Some((at, b)) = rx.recv().await {
            let mut when = at;
            if let Some(m) = mbit {
                free = free.max(at) + Duration::from_secs_f64(b.len() as f64 * 8.0 / (m * 1e6));
                when = free;
            }
            tokio::time::sleep_until(when).await;
            if w.write_all(&b).await.is_err() {
                return;
            }
        }
        let _ = w.shutdown().await;
    };
    tokio::join!(reader, writer);
}

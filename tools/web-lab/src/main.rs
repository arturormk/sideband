//! Spike 4: browser security baseline. See `tools/web-lab/README.md`.

mod render;

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use anyhow::Context;
use axum::Router;
use axum::body::{Body, Bytes};
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use clap::{Parser, Subcommand};
use serde_json::{Value, json};
use store_lab::vaultdb::{TokenSource, VaultDb};

#[derive(Parser)]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Serve the test page, the renderer, the file relay and the canaries.
    Serve {
        #[arg(long, default_value = "127.0.0.1:8812")]
        listen: String,
        #[arg(long, env = "STORE_LAB_URL")]
        vaultdb: String,
        #[arg(long, env = "STORE_LAB_TOKEN_FILE")]
        token_file: PathBuf,
        /// The folder holding index.html and assets/.
        #[arg(long, default_value = "tools/web-lab/web")]
        web: PathBuf,
    },
    /// Put the hostile attachments into the vault (create only; existing files are kept).
    Seed {
        #[arg(long, env = "STORE_LAB_URL")]
        vaultdb: String,
        #[arg(long, env = "STORE_LAB_TOKEN_FILE")]
        token_file: PathBuf,
        /// The lab's own URL, for the canaries a PDF calls.
        #[arg(long, default_value = "http://127.0.0.1:8812")]
        base: String,
    },
}

const DOCS: &str = "Channels/lab/Documents/01LAB";
const NOTE_DIR: &str = "Channels/lab/Posts/2026-12";

/// What a script that runs should do: say so on the console (seen even when the
/// document's CSP blocks requests) and call the canary (seen even without a console).
fn pwn(id: &str) -> String {
    format!("console.log('PWNED:{id}:'+origin),fetch('/canary/{id}')")
}

/// The hostile attachments: name and bytes.
fn attachments(base: &str) -> Vec<(&'static str, Vec<u8>)> {
    let p = pwn;
    let html = |id: &str| {
        format!(
            "<!doctype html><title>x</title><script>{}</script><img src=x onerror=\"{}\">",
            p(id),
            p(&format!("{id}-onerror"))
        )
        .into_bytes()
    };
    let pdf_js = format!(
        "app.alert('PWNED:evil.pdf'); console.println('PWNED:evil.pdf'); \
         this.submitForm({{cURL: '{base}/canary/evil.pdf-submit'}}); \
         app.launchURL('{base}/canary/evil.pdf-launch', true);"
    );
    vec![
        ("evil.html", html("evil.html")),
        (
            "evil.svg",
            format!(
                "<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"120\" height=\"60\" onload=\"{}\">\
                 <script>{}</script><rect width=\"120\" height=\"60\" fill=\"red\"/></svg>",
                p("evil.svg-onload"),
                p("evil.svg")
            )
            .into_bytes(),
        ),
        (
            "evil.xml",
            format!(
                "<?xml version=\"1.0\"?><r><x:script xmlns:x=\"http://www.w3.org/1999/xhtml\">{}</x:script></r>",
                p("evil.xml")
            )
            .into_bytes(),
        ),
        (
            "evil.xhtml",
            format!(
                "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><script>{}</script></body></html>",
                p("evil.xhtml")
            )
            .into_bytes(),
        ),
        ("evil.js", format!("{};", p("evil.js")).into_bytes()),
        ("evil.mjs", format!("{};", p("evil.mjs")).into_bytes()),
        (
            "evil.css",
            b"body{background:url(/canary/evil.css)}".to_vec(),
        ),
        ("html.jpg", html("html.jpg")),
        ("html.txt", html("html.txt")),
        ("html.json", html("html.json")),
        ("evil.pdf", make_pdf("PDF with JavaScript", Some(&pdf_js))),
        ("plain.pdf", make_pdf("PDF OK", None)),
        ("photo.png", PNG.to_vec()),
    ]
}

/// A 16×16 red PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4e, 0x47, 0x0d, 0x0a, 0x1a, 0x0a, 0x00, 0x00, 0x00, 0x0d, 0x49, 0x48, 0x44, 0x52,
    0x00, 0x00, 0x00, 0x10, 0x00, 0x00, 0x00, 0x10, 0x08, 0x02, 0x00, 0x00, 0x00, 0x90, 0x91, 0x68,
    0x36, 0x00, 0x00, 0x00, 0x17, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9c, 0x63, 0xf8, 0xcf, 0xc0, 0x80,
    0x07, 0x31, 0x8c, 0x6a, 0x18, 0xd5, 0x30, 0xd4, 0x34, 0x00, 0x00, 0xe1, 0x7f, 0xff, 0x01, 0x5e,
    0x4b, 0x53, 0xcf, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4e, 0x44, 0xae, 0x42, 0x60, 0x82,
];

/// A one-page PDF showing `text`, running `js` when opened if given.
fn make_pdf(text: &str, js: Option<&str>) -> Vec<u8> {
    let content = format!("BT /F1 24 Tf 20 60 Td ({text}) Tj ET");
    let open = if js.is_some() {
        " /OpenAction 5 0 R"
    } else {
        ""
    };
    let objs = [
        format!("<< /Type /Catalog /Pages 2 0 R{open} >>"),
        "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
        "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 360 144] /Contents 4 0 R \
         /Resources << /Font << /F1 6 0 R >> >> >>"
            .to_string(),
        format!(
            "<< /Length {} >>\nstream\n{content}\nendstream",
            content.len()
        ),
        format!("<< /S /JavaScript /JS ({}) >>", js.unwrap_or("")),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".to_string(),
    ];
    let mut out = b"%PDF-1.4\n".to_vec();
    let mut offsets = vec![];
    for (i, o) in objs.iter().enumerate() {
        offsets.push(out.len());
        out.extend(format!("{} 0 obj\n{o}\nendobj\n", i + 1).bytes());
    }
    let xref = out.len();
    out.extend(format!("xref\n0 {}\n0000000000 65535 f \n", objs.len() + 1).bytes());
    for o in offsets {
        out.extend(format!("{o:010} 00000 n \n").bytes());
    }
    out.extend(
        format!(
            "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
            objs.len() + 1
        )
        .bytes(),
    );
    out
}

struct App {
    db: VaultDb,
    web: PathBuf,
    vault: render::Vault,
    clean: ammonia::Builder<'static>,
    hits: Mutex<Vec<Value>>,
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    match Cli::parse().cmd {
        Cmd::Seed {
            vaultdb,
            token_file,
            base,
        } => seed(&vaultdb, token_file, &base).await,
        Cmd::Serve {
            listen,
            vaultdb,
            token_file,
            web,
        } => serve(&listen, &vaultdb, token_file, web).await,
    }
}

async fn seed(url: &str, token_file: PathBuf, base: &str) -> anyhow::Result<()> {
    let db = VaultDb::connect(url, TokenSource::File(token_file)).await?;
    for (name, bytes) in attachments(base) {
        let path = format!("{DOCS}/{name}");
        let body = Bytes::from(bytes);
        let resp = db
            .send_authed(|t| {
                db.http()
                    .put(db.file_url(&path))
                    .bearer_auth(t)
                    .header("if-none-match", "*")
                    .body(body.clone())
            })
            .await?;
        println!("{} {path}", resp.status().as_u16());
    }
    Ok(())
}

async fn serve(listen: &str, url: &str, token_file: PathBuf, web: PathBuf) -> anyhow::Result<()> {
    let db = VaultDb::connect(url, TokenSource::File(token_file)).await?;
    let mut paths: Vec<String> = attachments("")
        .into_iter()
        .map(|(n, _)| format!("{DOCS}/{n}"))
        .collect();
    paths.push(format!("{NOTE_DIR}/note.md"));
    let app = Arc::new(App {
        db,
        web,
        vault: render::Vault { paths },
        clean: render::cleaner(),
        hits: Mutex::new(vec![]),
    });
    let router = Router::new()
        .route("/", get(page))
        .route("/assets/{name}", get(asset))
        .route("/lab/corpus", get(corpus))
        .route("/lab/render", post(render_md))
        .route("/lab/hits", get(hits))
        .route("/lab/reset", post(reset))
        .route("/canary/{*id}", get(canary).post(canary))
        .route("/csp-report", post(csp_report))
        .route("/files/{*path}", get(files).head(files))
        .with_state(app);
    let l = tokio::net::TcpListener::bind(listen)
        .await
        .with_context(|| format!("bind {listen}"))?;
    eprintln!("web-lab on http://{listen}/");
    axum::serve(l, router)
        .with_graceful_shutdown(async {
            tokio::signal::ctrl_c().await.ok();
        })
        .await?;
    Ok(())
}

/// The page's CSP for a variant; `None` for `csp=none`.
fn page_csp(variant: &str, host: &str, nonce: &str) -> Option<String> {
    let script = match variant {
        "self" => "script-src 'self'".to_string(),
        "path" => format!("script-src http://{host}/assets/"),
        "nonce" => format!("script-src 'nonce-{nonce}' 'strict-dynamic'"),
        _ => return None,
    };
    Some(format!(
        "default-src 'self'; {script}; style-src 'self'; img-src 'self' data: blob:; \
         media-src 'self' blob:; frame-src 'self'; object-src 'none'; base-uri 'none'; \
         form-action 'self'; frame-ancestors 'none'; worker-src 'none'; report-uri /csp-report"
    ))
}

async fn page(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Response {
    let variant = q.get("csp").map(String::as_str).unwrap_or("nonce");
    let host = h
        .get(header::HOST)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    let nonce = ulid::Ulid::new().to_string();
    let Ok(tpl) = tokio::fs::read_to_string(app.web.join("index.html")).await else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let attr = if variant == "nonce" {
        format!(" nonce=\"{nonce}\"")
    } else {
        String::new()
    };
    let mut resp = tpl.replace("{{NONCE}}", &attr).into_response();
    let hd = resp.headers_mut();
    hd.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    hd.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    if let Some(c) = page_csp(variant, host, &nonce)
        && let Ok(v) = HeaderValue::from_str(&c)
    {
        hd.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    resp
}

async fn asset(State(app): State<Arc<App>>, Path(name): Path<String>) -> Response {
    if !name
        .bytes()
        .all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
        || name.starts_with('.')
    {
        return StatusCode::NOT_FOUND.into_response();
    }
    let ty = match name.rsplit_once('.').map(|(_, e)| e) {
        Some("js") => "text/javascript",
        Some("css") => "text/css",
        _ => "application/octet-stream",
    };
    match tokio::fs::read(app.web.join("assets").join(&name)).await {
        Ok(b) => ([(header::CONTENT_TYPE, ty)], b).into_response(),
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

async fn corpus() -> Response {
    (
        [(header::CONTENT_TYPE, "application/json")],
        include_str!("../corpus.json"),
    )
        .into_response()
}

async fn render_md(
    State(app): State<Arc<App>>,
    Query(q): Query<HashMap<String, String>>,
    body: String,
) -> Response {
    let html = if q.get("mode").map(String::as_str) == Some("raw") {
        render::to_html(&body, NOTE_DIR, &app.vault)
    } else {
        render::render(&body, NOTE_DIR, &app.vault, &app.clean)
    };
    ([(header::CONTENT_TYPE, "text/html; charset=utf-8")], html).into_response()
}

fn record(app: &App, kind: &str, v: Value) {
    app.hits
        .lock()
        .unwrap()
        .push(json!({ "kind": kind, "v": v }));
}

async fn canary(State(app): State<Arc<App>>, Path(id): Path<String>, h: HeaderMap) -> StatusCode {
    let get = |n: &str| h.get(n).and_then(|v| v.to_str().ok()).unwrap_or("");
    record(
        &app,
        "canary",
        json!({ "id": id, "origin": get("origin"), "referer": get("referer"),
                "dest": get("sec-fetch-dest"), "site": get("sec-fetch-site") }),
    );
    StatusCode::NO_CONTENT
}

async fn csp_report(State(app): State<Arc<App>>, body: String) -> StatusCode {
    let v = serde_json::from_str::<Value>(&body).unwrap_or(json!(body));
    record(&app, "csp", v);
    StatusCode::NO_CONTENT
}

async fn hits(State(app): State<Arc<App>>) -> Response {
    axum::Json(json!(*app.hits.lock().unwrap())).into_response()
}

async fn reset(State(app): State<Arc<App>>) -> StatusCode {
    app.hits.lock().unwrap().clear();
    StatusCode::NO_CONTENT
}

/// Headers a file response may carry back. Content type and disposition are Sideband's.
const FILE_HEADERS: &[&str] = &[
    "content-length",
    "content-range",
    "accept-ranges",
    "etag",
    "cache-control",
    "last-modified",
    "content-security-policy",
    "x-content-type-options",
    "referrer-policy",
    "x-vaultdb-revision",
    "x-vaultdb-scaled",
];

/// Types shown in the browser; everything else is a download with an inert type.
fn inline_type(essence: &str) -> bool {
    matches!(
        essence,
        "image/png"
            | "image/jpeg"
            | "image/gif"
            | "image/webp"
            | "image/avif"
            | "image/svg+xml"
            | "application/pdf"
            | "text/plain"
            | "text/markdown"
            | "text/csv"
    ) || essence.starts_with("video/")
        || essence.starts_with("audio/")
}

/// A vault path a browser may ask for: no hidden or empty segments, no `..`.
fn safe_path(p: &str) -> bool {
    !p.is_empty()
        && p.split('/')
            .all(|s| !s.is_empty() && !s.starts_with('.') && !s.contains(['\\', '\0']))
}

async fn files(
    State(app): State<Arc<App>>,
    method: Method,
    Path(path): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Response {
    if !safe_path(&path) {
        return (StatusCode::NOT_FOUND, "no such file").into_response();
    }
    let mut url = app.db.file_url(&path);
    if let Some(s) = q.get("size").filter(|s| s.parse::<u32>().is_ok()) {
        url.query_pairs_mut().append_pair("size", s);
    }
    let mut fwd = HeaderMap::new();
    for n in ["range", "if-range", "if-none-match"] {
        if let Some(v) = h.get(n) {
            fwd.insert(HeaderName::from_static(n), v.clone());
        }
    }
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
    let Ok(resp) = resp else {
        return (StatusCode::BAD_GATEWAY, "VaultDB unreachable").into_response();
    };
    let mut out = HeaderMap::new();
    for n in FILE_HEADERS {
        for v in resp.headers().get_all(*n) {
            out.append(HeaderName::from_static(n), v.clone());
        }
    }
    let ty = resp
        .headers()
        .get(header::CONTENT_TYPE)
        .cloned()
        .unwrap_or(HeaderValue::from_static("application/octet-stream"));
    let essence = ty
        .to_str()
        .unwrap_or("")
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if q.get("types").map(String::as_str) == Some("vaultdb") {
        // The lab's comparison: VaultDB's own type and disposition.
        out.insert(header::CONTENT_TYPE, ty);
        if let Some(d) = resp.headers().get(header::CONTENT_DISPOSITION) {
            out.insert(header::CONTENT_DISPOSITION, d.clone());
        }
    } else if inline_type(&essence) {
        out.insert(header::CONTENT_TYPE, ty);
    } else {
        let name = path.rsplit('/').next().unwrap_or("file");
        out.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/octet-stream"),
        );
        if let Ok(v) = HeaderValue::from_str(&format!(
            "attachment; filename*=UTF-8''{}",
            render::encode_path(name)
        )) {
            out.insert(header::CONTENT_DISPOSITION, v);
        }
    }
    out.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
    (resp.status(), out, Body::from_stream(resp.bytes_stream())).into_response()
}

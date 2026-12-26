//! End to end against a real `vaultdb serve` on a scratch vault (skipped when `vaultdb` isn't
//! on PATH; set VAULTDB to use another binary). Requests go through the router with the
//! identity headers LoginProxy would set.

use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use axum::Router;
use axum::body::Body;
use axum::http::{Method, Request, StatusCode};
use base64::Engine;
use http_body_util::BodyExt;
use serde_json::{Value, json};
use sideband::app::{App, Event};
use sideband::config::Config;
use tower::ServiceExt;

const ARTURO: &str = "11111111-1111-4111-8111-111111111111";
const AGENT: &str = "22222222-2222-4222-8222-222222222222";

struct Vault {
    child: Child,
    dir: PathBuf,
    url: String,
}

impl Drop for Vault {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The `vaultdb` to test against; None skips the tests, unless SIDEBAND_REQUIRE_VAULTDB is
/// set (CI's integration job), where a missing VaultDB must fail rather than pass silently.
fn vaultdb_bin() -> Option<String> {
    let bin = std::env::var("VAULTDB").unwrap_or_else(|_| "vaultdb".into());
    let found = Command::new(&bin)
        .arg("--version")
        .output()
        .ok()
        .filter(|o| o.status.success())
        .map(|_| bin);
    if found.is_none() && std::env::var_os("SIDEBAND_REQUIRE_VAULTDB").is_some() {
        panic!("SIDEBAND_REQUIRE_VAULTDB is set, but vaultdb wasn't found (VAULTDB=, PATH)");
    }
    found
}

async fn vault(name: &str) -> Option<Vault> {
    let Some(bin) = vaultdb_bin() else {
        eprintln!("vaultdb not found: skipping");
        return None;
    };
    let dir = PathBuf::from(env!("CARGO_TARGET_TMPDIR"))
        .join(format!("api-{name}-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(dir.join("vault")).unwrap();
    let port = std::net::TcpListener::bind("127.0.0.1:0")
        .unwrap()
        .local_addr()
        .unwrap()
        .port();
    let child = Command::new(bin)
        .arg("-C")
        .arg(dir.join("vault"))
        .args(["serve", "--port", &port.to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let url = format!("http://127.0.0.1:{port}");
    let v = Vault { child, dir, url };
    for _ in 0..100 {
        if v.dir.join("vault/.vaultdb/server.token").exists()
            && reqwest::get(format!("{}/api", v.url)).await.is_ok()
        {
            return Some(v);
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("vaultdb didn't start");
}

fn config(v: &Vault, state: &str) -> Config {
    let toml = format!(
        r#"
        [vaultdb]
        url = "{}"
        token_file = "{}"
        [server]
        socket = "{}"
        state = "{}"
        channels = ["general"]
        [limits]
        posts_per_minute = 1000
        channel_changes_per_minute = 1000
        "#,
        v.url,
        v.dir.join("vault/.vaultdb/server.token").display(),
        v.dir.join("sideband.sock").display(),
        v.dir.join(state).display(),
    );
    let cfg: Config = toml::from_str(&toml).unwrap();
    cfg.check().unwrap();
    cfg
}

async fn server(v: &Vault, state: &str) -> (Arc<App>, Router) {
    let (app, cursor) = sideband::start(config(v, state)).await.unwrap();
    sideband::spawn_background(&app, cursor);
    let r = sideband::api::router(app.clone());
    (app, r)
}

struct Resp {
    status: StatusCode,
    headers: axum::http::HeaderMap,
    body: Vec<u8>,
}

impl Resp {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }
    fn header(&self, n: &str) -> &str {
        self.headers
            .get(n)
            .and_then(|v| v.to_str().ok())
            .unwrap_or("")
    }
}

async fn send(
    r: &Router,
    method: Method,
    uri: &str,
    user: Option<&str>,
    headers: &[(&str, &str)],
    body: Body,
) -> Resp {
    let mut b = Request::builder().method(method).uri(uri);
    if let Some(u) = user {
        b = b
            .header("x-auth-user-id", u)
            .header("x-auth-session-id", "33333333-3333-4333-8333-333333333333")
            .header("x-auth-credential", "session")
            .header(
                "x-auth-user-kind",
                if u == AGENT { "service" } else { "person" },
            );
    }
    for (k, v) in headers {
        b = b.header(*k, *v);
    }
    let resp = r.clone().oneshot(b.body(body).unwrap()).await.unwrap();
    let status = resp.status();
    let headers = resp.headers().clone();
    let body = resp
        .into_body()
        .collect()
        .await
        .unwrap()
        .to_bytes()
        .to_vec();
    Resp {
        status,
        headers,
        body,
    }
}

async fn call(
    r: &Router,
    method: Method,
    uri: &str,
    user: Option<&str>,
    body: Option<Value>,
) -> Resp {
    let (h, b): (&[(&str, &str)], Body) = match body {
        Some(v) => (
            &[("content-type", "application/json")],
            Body::from(v.to_string()),
        ),
        None => (&[], Body::empty()),
    };
    send(r, method, uri, user, h, b).await
}

async fn onboard(r: &Router, user: &str, handle: &str) {
    let x = call(
        r,
        Method::POST,
        "/api/me/handle",
        Some(user),
        Some(json!({ "handle": handle })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
}

#[tokio::test]
async fn identity_and_handles() {
    let Some(v) = vault("identity").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;

    assert_eq!(
        call(&r, Method::GET, "/api/me", None, None).await.status,
        401
    );
    let me = call(&r, Method::GET, "/api/me", Some(ARTURO), None)
        .await
        .json();
    assert_eq!(me["handle"], Value::Null);
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "hi" })),
    )
    .await;
    assert_eq!(
        (x.status.as_u16(), x.json()["error"]["kind"].as_str()),
        (403, Some("no_handle"))
    );
    for bad in ["A", "../x", "con", "x y"] {
        let x = call(
            &r,
            Method::POST,
            "/api/me/handle",
            Some(ARTURO),
            Some(json!({ "handle": bad })),
        )
        .await;
        assert_eq!(x.status, 400, "{bad}");
    }
    onboard(&r, ARTURO, "arturo").await;
    let x = call(
        &r,
        Method::POST,
        "/api/me/handle",
        Some(ARTURO),
        Some(json!({ "handle": "other" })),
    )
    .await;
    assert_eq!(x.json()["error"]["kind"], "has_handle");
    let x = call(
        &r,
        Method::POST,
        "/api/me/handle",
        Some(AGENT),
        Some(json!({ "handle": "arturo" })),
    )
    .await;
    assert_eq!(x.json()["error"]["kind"], "handle_taken");
    onboard(&r, AGENT, "claude-dev").await;

    // The mapping is in the vault, readable without Sideband (C29).
    let n = app
        .db
        .read_note("Participants/claude-dev.md")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(n["properties"]["user_id"], AGENT);
    assert_eq!(n["properties"]["kind"], "service");
    let all = call(&r, Method::GET, "/api/participants", Some(ARTURO), None)
        .await
        .json();
    assert_eq!(all["participants"].as_array().unwrap().len(), 2);

    // A restart loads the directory from the vault.
    drop(app);
    let (_app2, r2) = server(&v, "state.sqlite.2").await;
    let me = call(&r2, Method::GET, "/api/me", Some(AGENT), None)
        .await
        .json();
    assert_eq!(me["handle"], "claude-dev");
}

#[tokio::test]
async fn publish_and_read() {
    let Some(v) = vault("publish").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "claude-dev").await;

    let mut ev = app.events.subscribe();
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(AGENT),
        Some(json!({
            "rationale": "Wherzdat sorts by untyped values.",
            "summary": "ORDER BY now sorts numbers numerically.",
            "body": "Details in [[TEST_RESULTS]].\n\n<script>alert(1)</script>",
            "tags": ["query", "#breaking-change", "Query"],
            "mentions": ["@arturo"],
            "documents": [{ "name": "TEST_RESULTS.md", "content": "# Results\n\nall pass" }],
        })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let p1 = x.json();
    assert_eq!(p1["seq"], 1);
    match tokio::time::timeout(Duration::from_secs(2), ev.recv())
        .await
        .unwrap()
        .unwrap()
    {
        Event::Post { seq, author, .. } => assert_eq!((seq, author.as_str()), (1, "claude-dev")),
        e => panic!("{e:?}"),
    }

    // The file in the vault: properties in their order, body as sent.
    let n = app
        .db
        .read_note(p1["path"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    let content = n["content"].as_str().unwrap();
    let keys: Vec<&str> = content
        .lines()
        .skip(1)
        .take(6)
        .map(|l| l.split(':').next().unwrap())
        .collect();
    assert_eq!(
        keys,
        ["type", "id", "channel", "seq", "author", "published"]
    );
    assert!(
        content.contains("<script>alert(1)</script>"),
        "the vault keeps the body as written"
    );

    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "thanks", "reply_to": p1["id"] })),
    )
    .await;
    assert_eq!(x.json()["seq"], 2);
    let bad = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "x", "mentions": ["nobody"] })),
    )
    .await;
    assert_eq!(bad.status, 400);
    for tag in ["v1.0", "1984", "two words"] {
        let bad = call(
            &r,
            Method::POST,
            "/api/channels/general/posts",
            Some(ARTURO),
            Some(json!({ "body": "x", "tags": [tag] })),
        )
        .await;
        assert_eq!(bad.status, 400, "{tag}");
        let m = bad.json()["error"]["message"].as_str().unwrap().to_string();
        assert!(
            m.contains("a tag is 1 to 40 letters"),
            "the rule, not only the tag: {m}"
        );
    }
    let bad = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "x", "author": "claude-dev" })),
    )
    .await;
    assert_eq!(
        bad.status.as_u16() / 100,
        4,
        "identity never comes from the body (C38)"
    );
    assert_eq!(
        call(
            &r,
            Method::POST,
            "/api/channels/nope/posts",
            Some(ARTURO),
            Some(json!({ "body": "x" }))
        )
        .await
        .status,
        404
    );

    // Summaries only, then since 1, full.
    let s = call(
        &r,
        Method::GET,
        "/api/channels/general/posts?detail=summary",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(s["last_seq"], 2);
    let first = &s["posts"][0];
    assert_eq!(first["summary"], "ORDER BY now sorts numbers numerically.");
    assert!(first.get("body").is_none() && first.get("html").is_none());
    assert_eq!(first["tags"], json!(["query", "breaking-change"]));
    assert_eq!(first["attachments"][0]["kind"], "markdown");
    let since = call(
        &r,
        Method::GET,
        "/api/channels/general/posts?after=1",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(since["posts"].as_array().unwrap().len(), 1);
    assert_eq!(since["posts"][0]["author"], "arturo");
    let full = call(
        &r,
        Method::GET,
        &format!("/api/posts/{}", p1["id"].as_str().unwrap()),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let html = full["html"].as_str().unwrap();
    assert!(!html.contains("<script"), "{html}");
    assert!(
        html.contains("href=\"/vault/Attachments/"),
        "the wikilink resolves: {html}"
    );

    // The document, as a note.
    let doc = full["attachments"][0]["path"].as_str().unwrap();
    let note = call(
        &r,
        Method::GET,
        &format!("/api/notes/{doc}"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert!(note["html"].as_str().unwrap().contains("all pass"));
}

#[tokio::test]
async fn attachments() {
    let Some(v) = vault("files").await else {
        return;
    };
    let (_app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "claude-dev").await;

    let d = call(
        &r,
        Method::POST,
        "/api/channels/general/drafts",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let id = d["id"].as_str().unwrap().to_string();

    // PUT: a PNG and a script.
    let png: &[u8] = b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR\0\0\0\x01\0\0\0\x01\x08\x02\0\0\0\x90wS\xde\0\0\0\x0cIDATx\x9cc\xf8\xcf\xc0\0\0\x03\x01\x01\0\xc9\xfe\x92\xef\0\0\0\0IEND\xaeB`\x82";
    let x = send(
        &r,
        Method::PUT,
        &format!("/api/drafts/{id}/files/My%20Photo.png"),
        Some(ARTURO),
        &[("content-length", &png.len().to_string())],
        Body::from(png),
    )
    .await;
    assert_eq!(x.status, 200, "{}", String::from_utf8_lossy(&x.body));
    assert_eq!(x.json()["name"], "My-Photo.png");
    let js = b"alert(document.cookie)";
    let x = send(
        &r,
        Method::PUT,
        &format!("/api/drafts/{id}/files/evil.js"),
        Some(ARTURO),
        &[("content-length", &js.len().to_string())],
        Body::from(&js[..]),
    )
    .await;
    assert_eq!(x.status, 200);
    // Not someone else's draft; no file without an extension; no Markdown.
    let x = send(
        &r,
        Method::PUT,
        &format!("/api/drafts/{id}/files/x.png"),
        Some(AGENT),
        &[("content-length", "3")],
        Body::from("abc"),
    )
    .await;
    assert_eq!(x.status, 404);
    for bad in ["README", "notes.md"] {
        let x = send(
            &r,
            Method::PUT,
            &format!("/api/drafts/{id}/files/{bad}"),
            Some(ARTURO),
            &[("content-length", "3")],
            Body::from("abc"),
        )
        .await;
        assert_eq!(x.status, 400, "{bad}");
    }

    // tus: create, then send the bytes; an open upload holds the publish back.
    let b64 = |s: &str| base64::engine::general_purpose::STANDARD.encode(s);
    let meta = format!("draft {},filename {}", b64(&id), b64("clip.txt"));
    let x = send(
        &r,
        Method::POST,
        "/uploads",
        Some(ARTURO),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-length", "11"),
            ("upload-metadata", &meta),
        ],
        Body::empty(),
    )
    .await;
    assert_eq!(x.status, 201, "{}", String::from_utf8_lossy(&x.body));
    let loc = x.header("location").to_string();
    assert!(loc.starts_with("/uploads/"));
    let held = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "draft": id, "body": "x" })),
    )
    .await;
    assert_eq!(held.json()["error"]["kind"], "uploading");
    assert_eq!(
        send(
            &r,
            Method::HEAD,
            &loc,
            Some(AGENT),
            &[("tus-resumable", "1.0.0")],
            Body::empty()
        )
        .await
        .status,
        404
    );
    let x = send(
        &r,
        Method::PATCH,
        &loc,
        Some(ARTURO),
        &[
            ("tus-resumable", "1.0.0"),
            ("upload-offset", "0"),
            ("content-type", "application/offset+octet-stream"),
            ("content-length", "11"),
        ],
        Body::from("hello world"),
    )
    .await;
    assert_eq!(x.status, 204, "{}", String::from_utf8_lossy(&x.body));

    let p = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "draft": id, "body": "see ![[My-Photo.png]]" })),
    )
    .await;
    assert_eq!(p.status, 200, "{}", p.json());
    let post = call(
        &r,
        Method::GET,
        &format!("/api/posts/{id}"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let names: Vec<&str> = post["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["My-Photo.png", "evil.js", "clip.txt"]);
    assert!(
        post["html"]
            .as_str()
            .unwrap()
            .contains("<img src=\"/files/Attachments/")
    );
    // A post may be only its attachments; a post with nothing at all is refused.
    let d2 = call(
        &r,
        Method::POST,
        "/api/channels/general/drafts",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let id2 = d2["id"].as_str().unwrap().to_string();
    let empty = json!({ "draft": id2, "body": "" });
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(empty.clone()),
    )
    .await;
    assert_eq!(x.status, 400, "a draft without files is not a post");
    let x = send(
        &r,
        Method::PUT,
        &format!("/api/drafts/{id2}/files/only.png"),
        Some(ARTURO),
        &[("content-length", &png.len().to_string())],
        Body::from(png),
    )
    .await;
    assert_eq!(x.status, 200);
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(empty),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": " " })),
    )
    .await;
    assert_eq!(x.status, 400);

    // A published draft takes no more files.
    let x = send(
        &r,
        Method::PUT,
        &format!("/api/drafts/{id}/files/late.png"),
        Some(ARTURO),
        &[("content-length", "3")],
        Body::from("abc"),
    )
    .await;
    assert_eq!(x.status, 409);

    // Downloads: Sideband's own protective headers; scripts are inert downloads (D12).
    let base = format!("/files/{}", sideband::posts::attachments_dir(&id));
    let img = send(
        &r,
        Method::GET,
        &format!("{base}/My-Photo.png"),
        Some(AGENT),
        &[],
        Body::empty(),
    )
    .await;
    assert_eq!(img.status, 200);
    assert_eq!(img.header("content-type"), "image/png");
    assert_eq!(
        img.header("content-security-policy"),
        sideband::files::SANDBOX_CSP
    );
    assert_eq!(img.header("x-content-type-options"), "nosniff");
    assert_eq!(img.header("cross-origin-resource-policy"), "same-origin");
    // Revalidated: a 304's headers are merged into the browser's copy: no type, and `inline`
    // (never `attachment`) for a file shown inline.
    let etag = img.header("etag").to_string();
    let again = send(
        &r,
        Method::GET,
        &format!("{base}/My-Photo.png"),
        Some(AGENT),
        &[("if-none-match", etag.as_str())],
        Body::empty(),
    )
    .await;
    assert_eq!(again.status, 304);
    assert_eq!(again.header("content-disposition"), "inline");
    assert!(again.headers.get("content-type").is_none());
    assert_eq!(
        again.header("content-security-policy"),
        sideband::files::SANDBOX_CSP
    );
    let s = send(
        &r,
        Method::GET,
        &format!("{base}/evil.js"),
        Some(AGENT),
        &[],
        Body::empty(),
    )
    .await;
    assert_eq!(s.header("content-type"), "application/octet-stream");
    assert!(s.header("content-disposition").starts_with("attachment"));
    let s_etag = s.header("etag").to_string();
    let s304 = send(
        &r,
        Method::GET,
        &format!("{base}/evil.js"),
        Some(AGENT),
        &[("if-none-match", s_etag.as_str())],
        Body::empty(),
    )
    .await;
    assert_eq!(s304.status, 304);
    assert!(s304.headers.get("content-disposition").is_none());
    let part = send(
        &r,
        Method::GET,
        &format!("{base}/clip.txt"),
        Some(AGENT),
        &[("range", "bytes=6-")],
        Body::empty(),
    )
    .await;
    assert_eq!(
        (part.status.as_u16(), part.body.as_slice()),
        (206, &b"world"[..])
    );
    for hidden in [
        "/files/.vaultdb/server.token",
        "/files/a/%2E%2E/.vaultdb/server.token",
        "/files/a/../b.png",
    ] {
        let x = send(&r, Method::GET, hidden, Some(AGENT), &[], Body::empty()).await;
        assert_eq!(x.status, 404, "{hidden}");
    }
    assert_eq!(
        send(
            &r,
            Method::GET,
            &format!("{base}/My-Photo.png"),
            None,
            &[],
            Body::empty()
        )
        .await
        .status,
        401
    );
}

#[tokio::test]
async fn scratchpad_entries() {
    let Some(v) = vault("scratch").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    let url = "/api/channels/general/scratchpad";

    let x = call(
        &r,
        Method::PUT,
        url,
        Some(ARTURO),
        Some(json!({ "heading": "Current focus", "text": "spike 4", "expected": null })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let x = call(
        &r,
        Method::PUT,
        url,
        Some(ARTURO),
        Some(json!({ "heading": "Open questions", "text": "- PDF in Safari?" })),
    )
    .await;
    assert_eq!(x.status, 200);
    let x = call(
        &r,
        Method::PUT,
        url,
        Some(ARTURO),
        Some(json!({ "heading": "Current focus", "text": "M2", "expected": "spike 4" })),
    )
    .await;
    assert_eq!(x.status, 200);
    let bad = call(
        &r,
        Method::PUT,
        url,
        Some(ARTURO),
        Some(json!({ "heading": "X", "text": "a\n## split" })),
    )
    .await;
    assert_eq!(bad.status, 400);

    // Someone edits the entry in Obsidian (here: straight through VaultDB).
    let path = "Channels/general/Scratchpad/arturo.md";
    let n = app.db.read_note(path).await.unwrap().unwrap();
    let mut ev = app.events.subscribe();
    app.db
        .write("edit_body", json!({ "path": path, "expected_revision": n["revision"],
            "edits": [{ "op": "replace_section", "heading": "## Current focus", "text": "M2, and the web client" }] }))
        .await
        .unwrap();
    // The follower tells clients (an external change to a scratchpad).
    let got = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Event::Scratchpad { author, .. }) = ev.recv().await {
                return author;
            }
        }
    })
    .await
    .expect("scratchpad event");
    assert_eq!(got, "arturo");

    // A client that saw the old text gets an entry conflict, never an overwrite.
    let x = call(
        &r,
        Method::PUT,
        url,
        Some(ARTURO),
        Some(json!({ "heading": "Current focus", "text": "mine", "expected": "M2" })),
    )
    .await;
    assert_eq!(x.status, 409);
    assert_eq!(x.json()["error"]["current"], "M2, and the web client");

    let list = call(&r, Method::GET, url, Some(ARTURO), None).await.json();
    let entries = &list["scratchpads"][0]["entries"];
    assert_eq!(entries.as_array().unwrap().len(), 2);
    assert_eq!(entries[1]["heading"], "Open questions");
    // Every channel's scratchpads at once.
    let all = call(&r, Method::GET, "/api/scratchpads", Some(ARTURO), None)
        .await
        .json();
    let pads = all["scratchpads"].as_array().unwrap();
    assert_eq!(pads.len(), 1, "{all}");
    assert_eq!(pads[0]["channel"], "general");
    assert_eq!(pads[0]["author"], "arturo");
    assert_eq!(pads[0]["entries"][1]["heading"], "Open questions");
    assert!(pads[0]["modified"].is_string(), "{all}");

    let x = call(
        &r,
        Method::DELETE,
        url,
        Some(ARTURO),
        Some(json!({ "heading": "Open questions", "expected": "- PDF in Safari?" })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let n = app.db.read_note(path).await.unwrap().unwrap();
    let content = n["content"].as_str().unwrap();
    assert!(
        content.ends_with("## Current focus\n\nM2, and the web client\n"),
        "{content:?}"
    );
}

#[tokio::test]
async fn state_is_rebuilt_from_the_vault() {
    let Some(v) = vault("rebuild").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    for i in 0..3 {
        let x = call(
            &r,
            Method::POST,
            "/api/channels/general/posts",
            Some(ARTURO),
            Some(json!({ "body": format!("post {i}") })),
        )
        .await;
        assert_eq!(x.status, 200);
    }
    drop(app);
    // A new, empty state: the sequence log comes back from the posts in the vault.
    let (_app, r2) = server(&v, "fresh.sqlite").await;
    let s = call(
        &r2,
        Method::GET,
        "/api/channels/general/posts",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(s["last_seq"], 3);
    assert_eq!(s["posts"][2]["body"], "post 2\n");
    let x = call(
        &r2,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "after" })),
    )
    .await;
    assert_eq!(x.json()["seq"], 4);
}

#[tokio::test]
async fn pages_and_login() {
    let Some(v) = vault("web").await else { return };
    {
        // The service worker (D35) acts for the whole site, is never kept stale, and may load
        // its notifications' icons.
        let web = v.dir.join("web");
        std::fs::create_dir_all(web.join("assets")).unwrap();
        std::fs::write(web.join("assets/sw.js"), "//").unwrap();
        let mut cfg = config(&v, "worker.sqlite");
        cfg.server.web = Some(web);
        let (app, _) = sideband::start(cfg).await.unwrap();
        let r = sideband::api::router(app);
        let x = call(&r, Method::GET, "/assets/sw.js", None, None).await;
        assert_eq!(x.header("service-worker-allowed"), "/");
        assert_eq!(x.header("cache-control"), "no-cache");
        assert!(
            x.header("content-security-policy")
                .contains("img-src 'self'")
        );
    }
    let (_app, r) = server(&v, "state.sqlite").await;
    let page = call(&r, Method::GET, "/login", None, None).await;
    assert_eq!(page.status, 200);
    let csp = page.header("content-security-policy");
    assert!(
        csp.contains("script-src 'nonce-")
            && csp.contains("'strict-dynamic'")
            && csp.contains("object-src 'none'"),
        "{csp}"
    );
    assert_eq!(page.header("cache-control"), "no-store");

    // Without LoginProxy's endpoint handling: refused.
    let x = send(
        &r,
        Method::POST,
        "/login",
        None,
        &[("content-type", "application/x-www-form-urlencoded")],
        Body::from("next=%2Fc%2Fgeneral"),
    )
    .await;
    assert_eq!(x.status, 400);
    let lp = |result: &'static str| {
        [
            ("content-type", "application/x-www-form-urlencoded"),
            ("x-auth-operation", "login"),
            ("x-auth-result", result),
        ]
    };
    let ok = send(
        &r,
        Method::POST,
        "/login",
        Some(ARTURO),
        &lp("success"),
        Body::from("next=%2Fc%2Fgeneral"),
    )
    .await;
    assert_eq!(
        (ok.status.as_u16(), ok.header("location")),
        (303, "/c/general")
    );
    let evil = send(
        &r,
        Method::POST,
        "/login",
        Some(ARTURO),
        &lp("success"),
        Body::from("next=%2F%2Fevil.example"),
    )
    .await;
    assert_eq!(evil.header("location"), "/");
    let fail = send(
        &r,
        Method::POST,
        "/login",
        None,
        &lp("failure"),
        Body::from("next=%2Fc%2Fgeneral"),
    )
    .await;
    assert_eq!(
        fail.header("location"),
        "/login?error=1&next=%2Fc%2Fgeneral"
    );

    // Multi-factor authentication: each answer of LoginProxy leads to a step of /login.
    let mfa = |extra: &'static [(&'static str, &'static str)], body: &'static str| {
        let r = r.clone();
        async move {
            let mut h = vec![
                ("content-type", "application/x-www-form-urlencoded"),
                ("x-auth-operation", "login"),
            ];
            h.extend_from_slice(extra);
            send(&r, Method::POST, "/login", None, &h, Body::from(body))
                .await
                .header("location")
                .to_string()
        }
    };
    let n = "next=%2Fc%2Fgeneral";
    assert_eq!(
        mfa(
            &[("x-auth-result", "pending"), ("x-auth-pending", "totp")],
            n
        )
        .await,
        "/login?step=code&next=%2Fc%2Fgeneral"
    );
    assert_eq!(
        mfa(
            &[
                ("x-auth-result", "pending"),
                ("x-auth-pending", "totp_enrollment")
            ],
            n
        )
        .await,
        "/login?step=enroll&next=%2Fc%2Fgeneral"
    );
    assert_eq!(
        mfa(
            &[
                ("x-auth-result", "failure"),
                ("x-auth-result-reason", "invalid_code")
            ],
            "step=enroll&next=%2Fc%2Fgeneral"
        )
        .await,
        "/login?step=enroll&error=code&next=%2Fc%2Fgeneral"
    );
    assert_eq!(
        mfa(
            &[
                ("x-auth-result", "failure"),
                ("x-auth-result-reason", "pending_expired")
            ],
            "step=code&next=%2Fc%2Fgeneral"
        )
        .await,
        "/login?error=expired&next=%2Fc%2Fgeneral"
    );
    assert_eq!(
        mfa(
            &[
                ("x-auth-result", "success"),
                ("x-auth-recovery-codes", "available")
            ],
            "step=enroll&next=%2Fc%2Fgeneral"
        )
        .await,
        "/login?step=recovery-codes&next=%2Fc%2Fgeneral"
    );
    let json = send(
        &r,
        Method::POST,
        "/login",
        None,
        &[
            ("content-type", "application/json"),
            ("accept", "application/json"),
            ("x-auth-operation", "login"),
            ("x-auth-result", "pending"),
            ("x-auth-pending", "totp"),
        ],
        Body::from(r#"{"next":"/c/general"}"#),
    )
    .await;
    assert_eq!(json.status, 200);
    let v = json.json();
    assert_eq!(
        (v["ok"].clone(), v["pending"].clone()),
        (json!(false), json!("code"))
    );
}

#[tokio::test]
async fn channels_are_made_by_participants() {
    let Some(v) = vault("channels").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let post = |ch: &str, body: &str, user: &'static str| {
        let (r, url, body) = (
            r.clone(),
            format!("/api/channels/{ch}/posts"),
            body.to_string(),
        );
        async move {
            call(
                &r,
                Method::POST,
                &url,
                Some(user),
                Some(json!({ "body": body })),
            )
            .await
        }
    };

    // Only well-formed names; the name is final, so a taken one is refused.
    for bad in ["Ideas", "#ideas", "a/b", "", "con"] {
        let x = call(
            &r,
            Method::POST,
            "/api/channels",
            Some(ARTURO),
            Some(json!({ "name": bad })),
        )
        .await;
        assert_eq!(x.status, 400, "{bad}: {}", x.json());
    }
    let x = call(
        &r,
        Method::POST,
        "/api/channels",
        Some(ARTURO),
        Some(json!({ "name": "general" })),
    )
    .await;
    assert_eq!(x.status, 409);
    assert_eq!(x.json()["error"]["kind"], "channel_exists");
    // Writing needs a handle; reading doesn't.
    let x = call(
        &r,
        Method::POST,
        "/api/channels",
        Some("33333333-3333-4333-8333-333333333333"),
        Some(json!({ "name": "nope" })),
    )
    .await;
    assert_eq!(x.status, 403, "{}", x.json());

    let x = call(&r, Method::POST, "/api/channels", Some(ARTURO),
        Some(json!({ "name": "ideas", "topic": "What could be", "description": "Anything **goes**." }))).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let c = x.json();
    assert_eq!(c["created_by"], "arturo");
    assert!(
        c["description_html"]
            .as_str()
            .unwrap()
            .contains("<strong>goes</strong>")
    );
    let note = app
        .db
        .read_note("Channels/ideas/_channel.md")
        .await
        .unwrap()
        .unwrap();
    assert_eq!(note["properties"]["type"], "sideband-channel");
    assert_eq!(note["properties"]["topic"], "What could be");

    let list = call(&r, Method::GET, "/api/channels", Some(AGENT), None)
        .await
        .json();
    let names: Vec<&str> = list["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(
        names,
        ["general", "ideas"],
        "configured first, then by name"
    );
    assert_eq!(post("ideas", "first idea", AGENT).await.json()["seq"], 1);

    // Changing the topic and description, by another participant; a stale revision is a
    // conflict that shows the channel as it is now.
    let rev = c["revision"].as_str().unwrap().to_string();
    let x = call(
        &r,
        Method::PATCH,
        "/api/channels/ideas",
        Some(AGENT),
        Some(
            json!({ "revision": rev, "topic": "Ideas, half-baked welcome",
                     "description": "Line one.\n\nLine two." }),
        ),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let c2 = x.json();
    assert_eq!(c2["changed"], true);
    assert_eq!(c2["updated_by"], "builder");
    assert_eq!(c2["description"], "Line one.\n\nLine two.");
    let note = app
        .db
        .call("read_note", json!({ "path": "Channels/ideas/_channel.md" }))
        .await
        .unwrap();
    let content = note["content"].as_str().unwrap();
    assert!(content.contains("created_by: arturo"), "{content}");
    assert!(
        content.ends_with("---\nLine one.\n\nLine two.\n"),
        "{content}"
    );
    let x = call(
        &r,
        Method::PATCH,
        "/api/channels/ideas",
        Some(ARTURO),
        Some(json!({ "revision": rev, "topic": "Mine" })),
    )
    .await;
    assert_eq!(x.status, 409);
    assert_eq!(x.json()["error"]["kind"], "channel_changed");
    assert_eq!(
        x.json()["error"]["current"]["topic"],
        "Ideas, half-baked welcome"
    );
    let x = call(
        &r,
        Method::PATCH,
        "/api/channels/ideas",
        Some(ARTURO),
        Some(json!({ "revision": rev, "topic": "two\nlines" })),
    )
    .await;
    assert_eq!(x.status, 400);

    // Archived: still readable, closed to writing; and back again.
    let rev = c2["revision"].as_str().unwrap().to_string();
    let x = call(
        &r,
        Method::PATCH,
        "/api/channels/ideas",
        Some(ARTURO),
        Some(json!({ "revision": rev, "archived": true })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["archived"], true);
    let x = post("ideas", "too late", ARTURO).await;
    assert_eq!(x.status, 409);
    assert_eq!(x.json()["error"]["kind"], "archived");
    let x = call(
        &r,
        Method::GET,
        "/api/channels/ideas/posts",
        Some(ARTURO),
        None,
    )
    .await;
    assert_eq!(x.json()["last_seq"], 1);
    let rev = call(&r, Method::GET, "/api/channels/ideas", Some(ARTURO), None)
        .await
        .json()["revision"]
        .clone();
    let x = call(
        &r,
        Method::PATCH,
        "/api/channels/ideas",
        Some(ARTURO),
        Some(json!({ "revision": rev, "archived": false })),
    )
    .await;
    assert_eq!(x.json()["archived"], false);
    assert_eq!(post("ideas", "second idea", ARTURO).await.status, 200);

    // A channel described in Obsidian (here: straight through VaultDB) appears live.
    let mut ev = app.events.subscribe();
    app.db
        .write(
            "create_note",
            json!({ "path": "Channels/from-obsidian/_channel.md",
        "properties": { "type": "sideband-channel", "topic": "Made elsewhere" }, "body": "Hi.\n" }),
        )
        .await
        .unwrap();
    let got = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Event::Channel { name }) = ev.recv().await {
                return name;
            }
        }
    })
    .await
    .expect("channel event");
    assert_eq!(got, "from-obsidian");
    let x = call(
        &r,
        Method::GET,
        "/api/channels/from-obsidian",
        Some(ARTURO),
        None,
    )
    .await;
    assert_eq!(x.json()["topic"], "Made elsewhere");
    assert_eq!(
        post("from-obsidian", "hello there", AGENT).await.status,
        200
    );

    // Recent: every channel, newest first, paged by the last post seen.
    let x = call(&r, Method::GET, "/api/posts?limit=2", Some(ARTURO), None)
        .await
        .json();
    let bodies: Vec<&str> = x["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["body"].as_str().unwrap())
        .collect();
    assert_eq!(bodies, ["hello there\n", "second idea\n"]);
    assert_eq!(x["posts"][0]["channel"], "from-obsidian");
    let last = x["posts"][1]["id"].as_str().unwrap();
    let x = call(
        &r,
        Method::GET,
        &format!("/api/posts?before={last}&detail=summary"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let rest: Vec<&str> = x["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["channel"].as_str().unwrap())
        .collect();
    assert_eq!(rest, ["ideas"]);
    assert!(x["posts"][0].get("body").is_none());
    let x = call(
        &r,
        Method::GET,
        "/api/posts?before=nope",
        Some(ARTURO),
        None,
    )
    .await;
    assert_eq!(x.status, 400);

    // A restart with a fresh state finds every channel and every post again.
    drop(app);
    let (_app, r2) = server(&v, "fresh.sqlite").await;
    let list = call(&r2, Method::GET, "/api/channels", Some(ARTURO), None)
        .await
        .json();
    let names: Vec<&str> = list["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["general", "from-obsidian", "ideas"]);
    let x = call(&r2, Method::GET, "/api/posts", Some(ARTURO), None)
        .await
        .json();
    assert_eq!(x["posts"].as_array().unwrap().len(), 3);
}

#[tokio::test]
async fn channels_have_properties_and_maps() {
    let Some(v) = vault("channel-props").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let path = "Channels/general/_channel.md";
    let rev = |r: &Router| {
        let r = r.clone();
        async move {
            call(&r, Method::GET, "/api/channels/general", Some(ARTURO), None)
                .await
                .json()["revision"]
                .as_str()
                .unwrap()
                .to_string()
        }
    };
    let patch = |r: &Router, user: &'static str, body: Value| {
        let r = r.clone();
        async move {
            call(
                &r,
                Method::PATCH,
                "/api/channels/general",
                Some(user),
                Some(body),
            )
            .await
        }
    };

    // Properties beside Sideband's own; the rest of the frontmatter stays as it was.
    let x = patch(
        &r,
        AGENT,
        json!({ "revision": rev(&r).await, "properties": { "set": {
        "holding": "Grupo Andes", "gla_m2": 48000, "open": true,
        "contact email": "ops@plaza.example", "brands": ["Zara", "Mango"] } } }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let c = x.json();
    assert_eq!(c["changed"], true);
    assert_eq!(c["updated_by"], "builder");
    assert_eq!(c["properties"]["holding"], "Grupo Andes");
    assert_eq!(c["properties"]["gla_m2"], "48000", "text as written");
    assert_eq!(c["properties"]["brands"], json!(["Zara", "Mango"]));
    assert_eq!(c["geo"], Value::Null);
    let note = app
        .db
        .call("read_note", json!({ "path": path }))
        .await
        .unwrap();
    let content = note["content"].as_str().unwrap();
    assert!(content.contains("gla_m2: 48000\n"), "a number: {content}");
    assert!(content.contains("open: true\n"), "{content}");
    assert!(content.contains("type: sideband-channel"), "{content}");

    // Setting what is already there writes nothing.
    let x = patch(
        &r,
        AGENT,
        json!({ "revision": rev(&r).await,
        "properties": { "set": { "gla_m2": 48000, "holding": "Grupo Andes" } } }),
    )
    .await;
    assert_eq!(x.json()["changed"], false, "{}", x.json());

    // Sideband's own keys, badly formed keys and values are refused.
    for bad in [
        json!({ "set": { "topic": "x" } }),
        json!({ "set": { "Archived": true } }),
        json!({ "set": { "geo": [1, 2, 3] } }),
        json!({ "set": { "a.b": "x" } }),
        json!({ "set": { "x": { "nested": 1 } } }),
        json!({ "set": { "x": null } }),
        json!({ "set": { "x": "two\nlines" } }),
        json!({ "remove": ["created_by"] }),
        json!({ "set": { "x": 1 }, "remove": ["x"] }),
    ] {
        let x = patch(
            &r,
            ARTURO,
            json!({ "revision": rev(&r).await, "properties": bad }),
        )
        .await;
        assert_eq!(x.status, 400, "{bad}: {}", x.json());
    }

    // At most 100 of its own, however a change is written: a key removed many times counts once.
    let many: serde_json::Map<String, Value> =
        (0..95).map(|i| (format!("k{i}"), json!(i))).collect();
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": rev(&r).await,
        "properties": { "set": many } }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let more: serde_json::Map<String, Value> =
        (95..110).map(|i| (format!("k{i}"), json!(i))).collect();
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": rev(&r).await,
        "properties": { "set": more, "remove": vec!["k0"; 50] } }),
    )
    .await;
    assert_eq!(x.status, 400, "{}", x.json());
    let all: Vec<String> = (0..95).map(|i| format!("k{i}")).collect();
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": rev(&r).await,
        "properties": { "remove": all } }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());

    // A map: checked, normalised, removed with null.
    for bad in [
        json!([95, 0, 3]),
        json!([0, 0, 20]),
        json!([0, 0, 2.5]),
        json!([0, 0]),
        json!("x"),
    ] {
        let x = patch(&r, ARTURO, json!({ "revision": rev(&r).await, "geo": bad })).await;
        assert!(x.status == 400 || x.status == 422, "{bad}: {}", x.status);
    }
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": rev(&r).await,
        "geo": [40.41680049, -3.7038, 15], "properties": { "remove": ["open", "nope"] } }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let c = x.json();
    assert_eq!(c["geo"], json!([40.4168, -3.7038, 15]));
    assert!(c["properties"].get("open").is_none());
    assert!(
        c["properties"].get("geo").is_none(),
        "geo isn't one of the channel's own"
    );
    let note = app.db.read_note(path).await.unwrap().unwrap();
    assert_eq!(
        note["properties"]["geo"],
        json!(["40.4168", "-3.7038", "15"])
    );

    // A new order: the keys that move are written again, with their types, in one batch.
    let keys = |c: &Value| -> Vec<String> {
        c["properties"]
            .as_object()
            .unwrap()
            .keys()
            .cloned()
            .collect()
    };
    assert_eq!(keys(&c), ["holding", "gla_m2", "contact email", "brands"]);
    let all = json!({ "holding": "Grupo Andes", "gla_m2": 48000,
        "contact email": "ops@plaza.example", "brands": ["Zara", "Mango"] });
    for (bad, set) in [
        (json!(["brands", "holding", "gla_m2"]), all.clone()),
        (
            json!(["brands", "holding", "gla_m2", "gla_m2"]),
            all.clone(),
        ),
        (
            json!(["brands", "holding", "gla_m2", "contact email", "x"]),
            all.clone(),
        ),
        (
            json!(["holding", "brands", "gla_m2", "contact email"]),
            json!({}),
        ),
    ] {
        let x = patch(
            &r,
            ARTURO,
            json!({ "revision": rev(&r).await, "properties": { "set": set, "order": bad } }),
        )
        .await;
        assert_eq!(x.status, 400, "{bad}: {}", x.json());
    }
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": rev(&r).await, "properties": { "set": all,
        "order": ["holding", "brands", "gla_m2", "contact email"] } }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["changed"], true);
    assert_eq!(
        keys(&x.json()),
        ["holding", "brands", "gla_m2", "contact email"]
    );
    let content = app.db.read_note(path).await.unwrap().unwrap()["content"]
        .as_str()
        .unwrap()
        .to_string();
    assert!(
        content.contains("gla_m2: 48000\n"),
        "still a number: {content}"
    );
    assert!(content.contains("geo:"), "the rest stays: {content}");
    // With a new key and a renamed one, as the editor sends them.
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": rev(&r).await, "properties": {
        "set": { "phone": "+34 600 000 000", "holding": "Grupo Andes", "brands": ["Zara", "Mango"],
                 "gla": 48000, "contact email": "ops@plaza.example" },
        "remove": ["gla_m2"],
        "order": ["phone", "holding", "brands", "gla", "contact email"] } }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(
        keys(&x.json()),
        ["phone", "holding", "brands", "gla", "contact email"]
    );
    // The same order again changes nothing.
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": rev(&r).await, "properties": {
        "set": { "phone": "+34 600 000 000" },
        "order": ["phone", "holding", "brands", "gla", "contact email"] } }),
    )
    .await;
    assert_eq!(x.json()["changed"], false, "{}", x.json());

    // Back as it was, for what follows.
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": rev(&r).await, "properties": {
        "set": { "gla_m2": 48000 }, "remove": ["gla", "phone"] } }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());

    // A stale revision is a conflict, as for the topic.
    let x = patch(&r, AGENT, json!({ "revision": "blake3:old", "geo": null })).await;
    assert_eq!(x.status, 409);
    assert_eq!(
        x.json()["error"]["current"]["geo"],
        json!([40.4168, -3.7038, 15])
    );

    // Search: words anywhere, properties by value.
    let names = |q: &'static str| {
        let r = r.clone();
        async move {
            let l = call(
                &r,
                Method::GET,
                &format!("/api/channels{q}"),
                Some(ARTURO),
                None,
            )
            .await
            .json();
            assert_eq!(l["maps"]["tiles"], "/tiles/{z}/{x}/{y}.png");
            l["channels"]
                .as_array()
                .unwrap()
                .iter()
                .map(|c| c["name"].as_str().unwrap().to_string())
                .collect::<Vec<_>>()
        }
    };
    call(
        &r,
        Method::POST,
        "/api/channels",
        Some(ARTURO),
        Some(json!({ "name": "other", "topic": "Nothing to see" })),
    )
    .await;
    assert_eq!(names("").await, ["general", "other"]);
    assert_eq!(names("?q=andes").await, ["general"]);
    assert_eq!(names("?q=mango+48000").await, ["general"]);
    assert_eq!(names("?q=see").await, ["other"]);
    assert_eq!(names("?prop=holding:grupo%20andes").await, ["general"]);
    assert_eq!(names("?prop=holding:andes").await, Vec::<String>::new());
    assert_eq!(names("?prop=brands:zara&prop=gla_m2").await, ["general"]);

    // Edited in Obsidian: a property with a key Sideband wouldn't make, and a map that isn't
    // one. Both are shown; the key may still be changed, the map replaced.
    let note = app.db.read_note(path).await.unwrap().unwrap();
    let mut ev = app.events.subscribe();
    app.db
        .write(
            "update_properties",
            json!({ "path": path,
            "expected_revision": note["revision"],
            "set": { "web.site": "https://plaza.example", "geo": "north of Madrid" } }),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        while !matches!(ev.recv().await, Ok(Event::Channel { .. })) {}
    })
    .await
    .expect("channel event");
    let c = call(&r, Method::GET, "/api/channels/general", Some(ARTURO), None)
        .await
        .json();
    assert_eq!(c["geo"], Value::Null);
    assert_eq!(c["properties"]["geo"], "north of Madrid");
    assert_eq!(c["properties"]["web.site"], "https://plaza.example");
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": c["revision"],
        "properties": { "set": { "web.site": "https://plaza-norte.example" } },
        "geo": [40.5, -3.7, 12] }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(
        x.json()["properties"]["web.site"],
        "https://plaza-norte.example"
    );
    assert_eq!(x.json()["geo"], json!([40.5, -3.7, 12]));
    let x = patch(
        &r,
        ARTURO,
        json!({ "revision": rev(&r).await, "geo": null }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["geo"], Value::Null);
    let note = app.db.read_note(path).await.unwrap().unwrap();
    assert!(note["properties"].get("geo").is_none());
}

#[tokio::test]
async fn posts_move_with_their_replies() {
    let Some(v) = vault("move").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let x = call(
        &r,
        Method::POST,
        "/api/channels",
        Some(ARTURO),
        Some(json!({ "name": "ideas" })),
    )
    .await;
    assert_eq!(x.status, 200);
    let publish = |ch: &'static str, user: &'static str, body: Value| {
        let r = r.clone();
        async move {
            let x = call(
                &r,
                Method::POST,
                &format!("/api/channels/{ch}/posts"),
                Some(user),
                Some(body),
            )
            .await;
            assert_eq!(x.status, 200, "{}", x.json());
            x.json()["id"].as_str().unwrap().to_string()
        }
    };
    let get = |uri: String| {
        let r = r.clone();
        async move { call(&r, Method::GET, &uri, Some(ARTURO), None).await.json() }
    };

    // general: 1 before, 2 the post (with a document), 3 a reply, 4 unrelated, 5 a reply to
    // the reply; ideas: 1, a reply from another channel (stays where it is).
    publish("general", ARTURO, json!({ "body": "before" })).await;
    let root = publish(
        "general",
        ARTURO,
        json!({ "body": "An idea, really.", "tags": ["idea"],
        "documents": [{ "name": "sketch.md", "content": "# Sketch" }] }),
    )
    .await;
    let reply = publish(
        "general",
        AGENT,
        json!({ "body": "Agreed.", "reply_to": root }),
    )
    .await;
    publish("general", ARTURO, json!({ "body": "unrelated" })).await;
    let reply2 = publish(
        "general",
        ARTURO,
        json!({ "body": "Thanks.", "reply_to": reply }),
    )
    .await;
    publish(
        "ideas",
        AGENT,
        json!({ "body": "From elsewhere.", "reply_to": root }),
    )
    .await;
    let old_path = get(format!("/api/posts/{root}")).await["path"]
        .as_str()
        .unwrap()
        .to_string();
    let before = app
        .db
        .call("read_note", json!({ "path": old_path }))
        .await
        .unwrap();

    // Refused: same channel, unknown channel, no handle.
    let mv = |id: String, to: &'static str, user: &'static str| {
        let r = r.clone();
        async move {
            call(
                &r,
                Method::POST,
                &format!("/api/posts/{id}/move"),
                Some(user),
                Some(json!({ "to": to })),
            )
            .await
        }
    };
    assert_eq!(mv(root.clone(), "general", ARTURO).await.status, 400);
    assert_eq!(mv(root.clone(), "nowhere", ARTURO).await.status, 404);
    assert_eq!(
        mv(
            root.clone(),
            "ideas",
            "33333333-3333-4333-8333-333333333333"
        )
        .await
        .status,
        403
    );

    // Anyone may move it, and the replies in its channel go along, in order.
    let mut ev = app.events.subscribe();
    let x = mv(root.clone(), "ideas", AGENT).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let moved: Vec<(String, i64, i64)> = x.json()["moved"]
        .as_array()
        .unwrap()
        .iter()
        .map(|m| {
            (
                m["id"].as_str().unwrap().to_string(),
                m["from_seq"].as_i64().unwrap(),
                m["seq"].as_i64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        moved,
        [
            (root.clone(), 2, 2),
            (reply.clone(), 3, 3),
            (reply2.clone(), 5, 4)
        ]
    );
    let got = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(Event::Moved { channel, to, ids }) = ev.recv().await {
                return (channel, to, ids.len());
            }
        }
    })
    .await
    .expect("moved event");
    assert_eq!(got, ("general".to_string(), "ideas".to_string(), 3));

    // The post: same id, the new channel and seq, its file otherwise byte for byte.
    let p = get(format!("/api/posts/{root}")).await;
    assert_eq!(
        (p["channel"].as_str(), p["seq"].as_i64()),
        (Some("ideas"), Some(2))
    );
    assert_eq!(p["body"], "An idea, really.\n");
    assert_eq!(p["moved_from"]["channel"], "general");
    assert_eq!(p["moved_from"]["by"], "builder");
    assert_eq!(p["attachments"][0]["name"], "sketch.md");
    let new_path = p["path"].as_str().unwrap();
    assert!(new_path.starts_with("Channels/ideas/Posts/"), "{new_path}");
    assert!(new_path.ends_with("-000002-arturo.md"), "{new_path}");
    let after = app
        .db
        .call("read_note", json!({ "path": new_path }))
        .await
        .unwrap();
    let (b, a) = (
        before["content"].as_str().unwrap(),
        after["content"].as_str().unwrap(),
    );
    assert!(
        a.ends_with(b.split_once("\n---\n").unwrap().1),
        "body kept:\n{a}"
    );
    assert!(a.contains("tags:") && a.contains("attachments:"), "{a}");
    let f = call(
        &r,
        Method::GET,
        &format!("/files/{}", p["attachments"][0]["path"].as_str().unwrap()),
        Some(ARTURO),
        None,
    )
    .await;
    assert_eq!(f.status, 200);

    // The old places say where the posts went; the channel stays gapless.
    let g = get("/api/channels/general/posts".into()).await;
    assert_eq!(g["last_seq"], 5);
    let seqs: Vec<(i64, bool)> = g["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            (
                p["seq"].as_i64().unwrap(),
                p.get("moved").is_some_and(|m| !m.is_null()),
            )
        })
        .collect();
    assert_eq!(
        seqs,
        [(1, false), (2, true), (3, true), (4, false), (5, true)]
    );
    // A channel's count is of the posts it holds, not of the notes left behind.
    assert_eq!(get("/api/channels/general".into()).await["posts"], 2);
    assert_eq!(get("/api/channels/ideas".into()).await["posts"], 4);
    let stub = &g["posts"][1];
    assert_eq!(stub["moved"]["id"], root.as_str());
    assert_eq!(stub["moved"]["channel"], "ideas");
    assert_eq!(stub["moved"]["by"], "builder");
    assert_ne!(stub["id"], root.as_str());
    let note = app
        .db
        .call("read_note", json!({ "path": old_path }))
        .await
        .unwrap();
    assert!(
        note["content"]
            .as_str()
            .unwrap()
            .contains("Moved to [[Channels/ideas/Posts/"),
        "{note}"
    );

    // ideas: its own post, then the thread; replies still resolve by id.
    let i = get("/api/channels/ideas/posts".into()).await;
    let bodies: Vec<&str> = i["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["body"].as_str().unwrap())
        .collect();
    assert_eq!(
        bodies,
        [
            "From elsewhere.\n",
            "An idea, really.\n",
            "Agreed.\n",
            "Thanks.\n"
        ]
    );
    assert_eq!(i["posts"][3]["reply_to"], reply.as_str());
    // Recent shows each post once, where it is now.
    let rc = get("/api/posts".into()).await;
    let ids: Vec<&str> = rc["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids.len(), 6);
    assert!(
        rc["posts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["moved"].is_null())
    );

    // Moved again, back: the first note follows it.
    let x = mv(reply2.clone(), "general", ARTURO).await;
    assert_eq!(x.json()["moved"][0]["seq"], 6, "{}", x.json());
    let g = get("/api/channels/general/posts".into()).await;
    assert_eq!(g["posts"][4]["moved"]["channel"], "general");
    assert_eq!(g["posts"][4]["moved"]["seq"], 6);
    // An archived channel takes nothing in.
    let rev = get("/api/channels/general".into()).await["revision"].clone();
    call(
        &r,
        Method::PATCH,
        "/api/channels/general",
        Some(ARTURO),
        Some(json!({ "revision": rev, "archived": true })),
    )
    .await;
    let x = mv(root.clone(), "general", ARTURO).await;
    assert_eq!(x.json()["error"]["kind"], "archived");

    // Rebuilt from the vault: the same log, notes and all.
    drop(app);
    let (_app, r2) = server(&v, "fresh.sqlite").await;
    let g2 = call(
        &r2,
        Method::GET,
        "/api/channels/general/posts",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(g2["posts"].as_array().unwrap().len(), 6);
    assert_eq!(g2["posts"][1]["moved"]["channel"], "ideas");
    let p2 = call(
        &r2,
        Method::GET,
        &format!("/api/posts/{root}"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(
        (p2["channel"].as_str(), p2["seq"].as_i64()),
        (Some("ideas"), Some(2))
    );
    let rc2 = call(&r2, Method::GET, "/api/posts", Some(ARTURO), None)
        .await
        .json();
    assert_eq!(rc2["posts"].as_array().unwrap().len(), 6);
}

#[tokio::test]
async fn a_post_shows_its_conversation() {
    let Some(v) = vault("conversation").await else {
        return;
    };
    let (_app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let x = call(
        &r,
        Method::POST,
        "/api/channels",
        Some(ARTURO),
        Some(json!({ "name": "ideas" })),
    )
    .await;
    assert_eq!(x.status, 200);
    let publish = |ch: &'static str, user: &'static str, body: Value| {
        let r = r.clone();
        async move {
            let x = call(
                &r,
                Method::POST,
                &format!("/api/channels/{ch}/posts"),
                Some(user),
                Some(body),
            )
            .await;
            assert_eq!(x.status, 200, "{}", x.json());
            x.json()["id"].as_str().unwrap().to_string()
        }
    };
    let get = |uri: String| {
        let r = r.clone();
        async move {
            let x = call(&r, Method::GET, &uri, Some(ARTURO), None).await;
            (x.status, x.json())
        }
    };

    // root ← a ← a2, root ← b (in another channel); and one unrelated.
    let root = publish(
        "general",
        ARTURO,
        json!({ "body": "An idea, in five words.", "rationale": "For whoever builds it." }),
    )
    .await;
    let lone = publish("general", ARTURO, json!({ "body": "unrelated" })).await;
    let a = publish(
        "general",
        AGENT,
        json!({ "body": "Agreed.", "reply_to": root }),
    )
    .await;
    let b = publish(
        "ideas",
        AGENT,
        json!({ "body": "From elsewhere.", "summary": "Seen from ideas", "reply_to": root }),
    )
    .await;
    let a2 = publish(
        "general",
        ARTURO,
        json!({ "body": "Thanks.", "reply_to": a }),
    )
    .await;

    // Reply counts, for the web client: in lists, in Recent and for one post.
    let (_, l) = get("/api/channels/general/posts".into()).await;
    let count = |id: &str| {
        l["posts"]
            .as_array()
            .unwrap()
            .iter()
            .find(|p| p["id"] == id)
            .unwrap()["replies"]
            .clone()
    };
    assert_eq!(count(&root), 2);
    assert_eq!(count(&a), 1);
    assert_eq!(count(&lone), 0);
    assert_eq!(count(&a2), 0);
    assert_eq!(get(format!("/api/posts/{root}")).await.1["replies"], 2);
    let (_, rec) = get("/api/posts".into()).await;
    assert!(
        rec["posts"]
            .as_array()
            .unwrap()
            .iter()
            .all(|p| p["replies"].is_number())
    );

    // The same conversation from any post in it: the first post up, every reply down.
    for from in [&root, &a, &a2, &b] {
        let (s, c) = get(format!("/api/posts/{from}/conversation")).await;
        assert_eq!(s, 200, "{c}");
        assert_eq!(c["root"], root.as_str());
        assert_eq!(c["truncated"], false);
        let ids: Vec<&str> = c["posts"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["id"].as_str().unwrap())
            .collect();
        assert_eq!(
            ids,
            vec![root.as_str(), a.as_str(), b.as_str(), a2.as_str()]
        );
        let first = &c["posts"][0];
        assert_eq!(first["words"], 5);
        assert_eq!(first["rationale"], "For whoever builds it.");
        assert!(first.get("body").is_none() && first.get("html").is_none());
        assert_eq!(c["posts"][2]["channel"], "ideas");
        assert_eq!(c["posts"][2]["reply_to"], root.as_str());
    }
    // A post on its own is a conversation of one.
    let (_, c) = get(format!("/api/posts/{lone}/conversation")).await;
    assert_eq!(c["posts"].as_array().unwrap().len(), 1);
    // Unknown posts.
    assert_eq!(get("/api/posts/nope/conversation".into()).await.0, 404);
    assert_eq!(
        get("/api/posts/01JF0000000000000000000000/conversation".into())
            .await
            .0,
        404
    );
}

#[tokio::test]
async fn a_move_cut_short_is_undone_at_startup() {
    let Some(v) = vault("move-crash").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    call(
        &r,
        Method::POST,
        "/api/channels",
        Some(ARTURO),
        Some(json!({ "name": "ideas" })),
    )
    .await;
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "stay" })),
    )
    .await;
    let id = x.json()["id"].as_str().unwrap().to_string();
    // Sideband stopped after recording the move, before VaultDB wrote anything.
    app.st
        .begin_move("general", 1, &id, &ulid::Ulid::new().to_string())
        .unwrap();
    app.st
        .alloc_seq("ideas", &id, |s| {
            format!("Channels/ideas/Posts/2026-12/x-{s:06}-arturo.md")
        })
        .unwrap();
    drop((app, r));
    let (_app, r) = server(&v, "state.sqlite").await;
    let p = call(
        &r,
        Method::GET,
        &format!("/api/posts/{id}"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(
        (p["channel"].as_str(), p["seq"].as_i64()),
        (Some("general"), Some(1)),
        "{p}"
    );
    assert!(p["moved"].is_null());
    let i = call(
        &r,
        Method::GET,
        "/api/channels/ideas/posts",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(i["last_seq"], 0);
}

#[tokio::test]
async fn settings_live_in_the_profile() {
    let Some(v) = vault("settings").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    let put = |user: &'static str, body: Value| {
        let r = r.clone();
        async move { call(&r, Method::PUT, "/api/me/settings", Some(user), Some(body)).await }
    };
    // A handle first: the settings are its profile's.
    assert_eq!(put(ARTURO, json!({ "theme": "dark" })).await.status, 403);
    onboard(&r, ARTURO, "arturo").await;
    let me = call(&r, Method::GET, "/api/me", Some(ARTURO), None)
        .await
        .json();
    assert_eq!(me["settings"], json!({ "theme": null, "language": null }));

    let x = put(ARTURO, json!({ "theme": "dark", "language": "es" })).await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json(), json!({ "theme": "dark", "language": "es" }));
    for bad in [
        json!({ "theme": "blue" }),
        json!({ "language": "fr" }),
        json!({ "font": "big" }),
    ] {
        assert!(
            put(ARTURO, bad.clone()).await.status.is_client_error(),
            "{bad}"
        );
    }
    let n = app
        .db
        .call("read_note", json!({ "path": "Participants/arturo.md" }))
        .await
        .unwrap();
    let content = n["content"].as_str().unwrap();
    assert!(
        content.contains("theme: dark") && content.contains("language: es"),
        "{content}"
    );
    assert!(content.contains("user_id: "), "the rest stays: {content}");

    // Changed in the vault (Obsidian, say): the next /api/me has it.
    let mut ev = app.events.subscribe();
    app.db
        .write(
            "update_properties",
            json!({ "path": "Participants/arturo.md",
            "expected_revision": n["revision"], "set": { "language": "en" } }),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Event::Participant { handle }) = ev.recv().await
                && handle == "arturo"
            {
                return;
            }
        }
    })
    .await
    .expect("participant event");
    let me = call(&r, Method::GET, "/api/me", Some(ARTURO), None)
        .await
        .json();
    assert_eq!(me["settings"], json!({ "theme": "dark", "language": "en" }));
}

#[tokio::test]
async fn channel_layouts_are_each_participants_own() {
    let Some(v) = vault("layout").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    let put = |user: &'static str, body: Value| {
        let r = r.clone();
        async move {
            call(
                &r,
                Method::PUT,
                "/api/me/channel-layout",
                Some(user),
                Some(body),
            )
            .await
        }
    };
    assert_eq!(
        put(ARTURO, json!({ "layout": {}, "previous": null }))
            .await
            .status,
        403
    );
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let me = |user: &'static str| {
        let r = r.clone();
        async move {
            call(&r, Method::GET, "/api/me", Some(user), None)
                .await
                .json()
        }
    };
    let empty = json!({ "folders": [], "channels": {} });
    assert_eq!(me(ARTURO).await["channel_layout"], empty);

    let layout = json!({
        "folders": ["Kanban/Doing", "Kanban/Done"],
        "channels": { "general": { "name": "(1) General", "folder": "Kanban/Doing" } }
    });
    let x = put(ARTURO, json!({ "layout": layout, "previous": empty })).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let saved = json!({
        "folders": ["Kanban", "Kanban/Doing", "Kanban/Done"],
        "channels": { "general": { "name": "(1) General", "folder": "Kanban/Doing" } }
    });
    assert_eq!(x.json(), saved);
    assert_eq!(me(ARTURO).await["channel_layout"], saved);
    // Nobody else's view changes, and channels keep their names.
    assert_eq!(me(AGENT).await["channel_layout"], empty);
    let chans = call(&r, Method::GET, "/api/channels", Some(AGENT), None)
        .await
        .json();
    assert!(
        chans["channels"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "general")
    );

    // Refused: too deep, a bad channel name, unknown keys.
    for bad in [
        json!({ "folders": ["a/b/c/d"] }),
        json!({ "channels": { "No Such": { "name": "x" } } }),
        json!({ "channels": { "general": { "colour": "red" } } }),
    ] {
        let x = put(ARTURO, json!({ "layout": bad, "previous": saved })).await;
        assert_eq!(x.status, 400, "{bad}: {}", x.json());
    }
    // Made against a layout that has changed since: the current one comes back.
    let x = put(ARTURO, json!({ "layout": empty, "previous": empty })).await;
    assert_eq!(x.status, 409);
    assert_eq!(x.json()["error"]["kind"], "layout_changed");
    assert_eq!(x.json()["error"]["current"], saved);

    // In the vault, readable and editable in Obsidian.
    let n = app
        .db
        .call("read_note", json!({ "path": "Participants/arturo.md" }))
        .await
        .unwrap();
    let content = n["content"].as_str().unwrap();
    assert!(
        content.contains("channel_layout:") && content.contains("(1) General"),
        "{content}"
    );
    let mut ev = app.events.subscribe();
    app.db
        .write(
            "update_properties",
            json!({ "path": "Participants/arturo.md", "expected_revision": n["revision"],
                    "set": { "channel_layout": { "folders": ["Mine", "a/b/c/d"] } } }),
        )
        .await
        .unwrap();
    tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Event::Participant { handle }) = ev.recv().await
                && handle == "arturo"
            {
                return;
            }
        }
    })
    .await
    .expect("participant event");
    // What is valid counts.
    let mine = json!({ "folders": ["Mine"], "channels": {} });
    assert_eq!(me(ARTURO).await["channel_layout"], mine);

    // Emptied: the property goes.
    let x = put(ARTURO, json!({ "layout": {}, "previous": mine })).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let n = app
        .db
        .call("read_note", json!({ "path": "Participants/arturo.md" }))
        .await
        .unwrap();
    assert!(!n["content"].as_str().unwrap().contains("channel_layout"));
}

#[tokio::test]
async fn channels_are_renamed_offline() {
    let Some(v) = vault("rename").await else {
        return;
    };
    // A server whose follower doesn't run: its changes are followed after the rename.
    let (app, _cursor) = sideband::start(config(&v, "state.sqlite")).await.unwrap();
    let r = sideband::api::router(app.clone());
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let x = call(
        &r,
        Method::POST,
        "/api/channels",
        Some(ARTURO),
        Some(json!({ "name": "mall-a", "topic": "Mall A", "description": "Its *signage*." })),
    )
    .await;
    assert_eq!(x.status, 200);
    let publish = |ch: &'static str, user: &'static str, body: Value| {
        let r = r.clone();
        async move {
            let x = call(
                &r,
                Method::POST,
                &format!("/api/channels/{ch}/posts"),
                Some(user),
                Some(body),
            )
            .await;
            assert_eq!(x.status, 200, "{}", x.json());
            x.json()["id"].as_str().unwrap().to_string()
        }
    };
    let mv = |id: String, to: &'static str| {
        let r = r.clone();
        async move {
            let x = call(
                &r,
                Method::POST,
                &format!("/api/posts/{id}/move"),
                Some(ARTURO),
                Some(json!({ "to": to })),
            )
            .await;
            assert_eq!(x.status, 200, "{}", x.json());
        }
    };
    // mall-a: 1 with a document, 2 a reply, 3 moved to general; general: 1 moved to mall-a (4).
    let first = publish(
        "mall-a",
        ARTURO,
        json!({ "body": "Screens.", "documents": [{ "name": "plan.md", "content": "# Plan" }] }),
    )
    .await;
    publish(
        "mall-a",
        AGENT,
        json!({ "body": "Seen.", "reply_to": first }),
    )
    .await;
    let out = publish("mall-a", ARTURO, json!({ "body": "Not here." })).await;
    let into = publish("general", AGENT, json!({ "body": "Belongs in mall-a." })).await;
    mv(out.clone(), "general").await;
    mv(into.clone(), "mall-a").await;
    let x = call(
        &r,
        Method::PUT,
        "/api/channels/mall-a/scratchpad",
        Some(ARTURO),
        Some(json!({ "heading": "Focus", "text": "screens" })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let first_path = call(
        &r,
        Method::GET,
        &format!("/api/posts/{first}"),
        Some(ARTURO),
        None,
    )
    .await
    .json()["path"]
        .as_str()
        .unwrap()
        .to_string();
    // Arturo files the channel in a folder of his own, under a name of his own (D24).
    let x = call(
        &r,
        Method::PUT,
        "/api/me/channel-layout",
        Some(ARTURO),
        Some(json!({ "previous": null,
            "layout": { "channels": { "mall-a": { "name": "(2024) Mall A", "folder": "Malls" } } } })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    // A note of someone else's linking to a post of the channel.
    app.db
        .write(
            "create_note",
            json!({ "path": "Notes/Malls.md",
                    "body": format!("See [[{}]].\n", first_path.trim_end_matches(".md")) }),
        )
        .await
        .unwrap();
    // Read marks follow the channel's new name (D27).
    let x = call(
        &r,
        Method::POST,
        "/api/me/read",
        Some(AGENT),
        Some(json!({ "channels": { "mall-a": 99 } })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["read"]["mall-a"], 4);
    drop(r);
    drop(app);

    let cfg = config(&v, "state.sqlite");
    let opts = sideband::rename::Options::default();
    let rename = |old: &'static str, new: &'static str, opts| {
        let cfg = cfg.clone();
        async move { sideband::rename::rename_channel(&cfg, old, new, opts).await }
    };
    // Refused: a taken name, a bad one, a missing channel, a configured one.
    assert!(rename("mall-a", "general", opts).await.is_err());
    assert!(rename("mall-a", "Mall B", opts).await.is_err());
    assert!(rename("nowhere", "mall-b", opts).await.is_err());
    assert!(rename("general", "lobby", opts).await.is_err());
    // A dry run changes nothing.
    let dry = sideband::rename::Options {
        dry_run: true,
        ..opts
    };
    let lines = rename("mall-a", "mall-b", dry).await.unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("would change properties in")),
        "{lines:?}"
    );
    assert!(v.dir.join("vault/Channels/mall-a/_channel.md").exists());

    let lines = rename("mall-a", "mall-b", opts).await.unwrap();
    assert!(
        lines.last().unwrap().contains("renamed mall-a to mall-b"),
        "{lines:?}"
    );
    assert!(!v.dir.join("vault/Channels/mall-a").exists());
    // Once is enough: nothing names mall-a any more.
    assert!(rename("mall-a", "mall-b", opts).await.is_err());

    // The server again, now following the changes made meanwhile.
    let (app, r) = server(&v, "state.sqlite").await;
    let mut ev = app.events.subscribe();
    let get = |uri: String| {
        let r = r.clone();
        async move { call(&r, Method::GET, &uri, Some(ARTURO), None).await.json() }
    };
    let chans: Vec<String> = get("/api/channels".into()).await["channels"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| c["name"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(chans, ["general", "mall-b"]);
    let read = call(&r, Method::GET, "/api/channels", Some(AGENT), None)
        .await
        .json()["read"]
        .clone();
    assert_eq!(read["mall-b"], 4, "{read}");
    assert!(read.get("mall-a").is_none(), "{read}");
    let c = get("/api/channels/mall-b".into()).await;
    assert_eq!(
        (c["topic"].as_str(), c["description"].as_str()),
        (Some("Mall A"), Some("Its *signage*."))
    );
    assert_eq!(c["last_seq"], 4);
    assert_eq!(c["posts"], 3);
    // Arturo's own layout follows the channel (D24).
    assert_eq!(
        get("/api/me".into()).await["channel_layout"]["channels"],
        json!({ "mall-b": { "name": "(2024) Mall A", "folder": "Malls" } })
    );

    let posts = get("/api/channels/mall-b/posts".into()).await;
    let seqs: Vec<(i64, bool)> = posts["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| {
            assert_eq!(p["channel"], "mall-b");
            (
                p["seq"].as_i64().unwrap(),
                p.get("moved").is_some_and(|m| !m.is_null()),
            )
        })
        .collect();
    assert_eq!(seqs, [(1, false), (2, false), (3, true), (4, false)]);
    let p = get(format!("/api/posts/{first}")).await;
    assert!(
        p["path"]
            .as_str()
            .unwrap()
            .starts_with("Channels/mall-b/Posts/"),
        "{p}"
    );
    let att = p["attachments"][0]["path"].as_str().unwrap();
    // Attachments are filed outside channels (D18): the rename left them where they were.
    assert!(att.starts_with("Attachments/"), "{att}");
    let f = call(
        &r,
        Method::GET,
        &format!("/files/{att}"),
        Some(ARTURO),
        None,
    )
    .await;
    assert_eq!(f.status, 200);
    // Where posts came from and went.
    assert_eq!(
        get(format!("/api/posts/{into}")).await["moved_from"]["channel"],
        "general"
    );
    assert_eq!(
        get(format!("/api/posts/{out}")).await["moved_from"]["channel"],
        "mall-b"
    );
    let g = get("/api/channels/general/posts".into()).await;
    let stub = g["posts"]
        .as_array()
        .unwrap()
        .iter()
        .find(|p| p.get("moved").is_some_and(|m| !m.is_null()))
        .unwrap()
        .clone();
    assert_eq!(stub["moved"]["channel"], "mall-b", "{stub}");
    // The scratchpad, and the link from elsewhere.
    let s = get("/api/channels/mall-b/scratchpad".into()).await;
    assert_eq!(s["scratchpads"][0]["entries"][0]["heading"], "Focus", "{s}");
    let note = app
        .db
        .call(
            "read_note",
            json!({ "path": "Notes/Malls.md", "part": "all" }),
        )
        .await
        .unwrap();
    assert!(
        note["content"]
            .as_str()
            .unwrap()
            .contains("[[Channels/mall-b/Posts/"),
        "{note}"
    );
    // Posts go on from the last seq.
    let n = publish_to(&r, "mall-b").await;
    assert_eq!(get(format!("/api/posts/{n}")).await["seq"], 5);

    // The rename's own writes are not taken for edits made outside Sideband.
    let flagged = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(Event::External { path, .. }) = ev.recv().await {
                return path;
            }
        }
    })
    .await;
    assert!(flagged.is_err(), "flagged: {flagged:?}");
}

#[tokio::test]
async fn handles_are_renamed_offline() {
    let Some(v) = vault("rename-handle").await else {
        return;
    };
    // A server whose follower doesn't run: its changes are followed after the rename.
    let (app, _cursor) = sideband::start(config(&v, "state.sqlite")).await.unwrap();
    let r = sideband::api::router(app.clone());
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let ok = |x: &Resp| assert!(x.status == 200, "{}", x.json());
    // The agent makes a channel, posts in it (edited once), is mentioned in a reply, keeps a
    // scratchpad with a removed entry, saves a wiki page and moves Arturo's post.
    let x = call(
        &r,
        Method::POST,
        "/api/channels",
        Some(AGENT),
        Some(json!({ "name": "builds", "topic": "Builds" })),
    )
    .await;
    ok(&x);
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(AGENT),
        Some(json!({ "body": "Build 1 is green." })),
    )
    .await;
    ok(&x);
    let mine = x.json()["id"].as_str().unwrap().to_string();
    let rev = call(
        &r,
        Method::GET,
        &format!("/api/posts/{mine}"),
        Some(AGENT),
        None,
    )
    .await
    .json()["revision"]
        .clone();
    let x = call(
        &r,
        Method::PATCH,
        &format!("/api/posts/{mine}"),
        Some(AGENT),
        Some(json!({ "revision": rev, "body": "Build 1 is green, really." })),
    )
    .await;
    ok(&x);
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "Thanks, @builder.", "reply_to": mine, "mentions": ["builder"] })),
    )
    .await;
    ok(&x);
    let reply = x.json()["id"].as_str().unwrap().to_string();
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "About builds." })),
    )
    .await;
    ok(&x);
    let moved = x.json()["id"].as_str().unwrap().to_string();
    let x = call(
        &r,
        Method::POST,
        &format!("/api/posts/{moved}/move"),
        Some(AGENT),
        Some(json!({ "to": "builds" })),
    )
    .await;
    ok(&x);
    let pad = "/api/channels/general/scratchpad";
    for (h, t) in [("Now", "build 2"), ("Old", "build 0")] {
        let x = call(
            &r,
            Method::PUT,
            pad,
            Some(AGENT),
            Some(json!({ "heading": h, "text": t })),
        )
        .await;
        ok(&x);
    }
    let x = call(
        &r,
        Method::DELETE,
        pad,
        Some(AGENT),
        Some(json!({ "heading": "Old", "history": "keep" })),
    )
    .await;
    ok(&x);
    let x = call(
        &r,
        Method::PUT,
        &wiki_url("Builds", ""),
        Some(AGENT),
        Some(json!({ "text": "How we build.", "revision": null })),
    )
    .await;
    ok(&x);
    // A note of someone else's linking to the agent's profile.
    app.db
        .write(
            "create_note",
            json!({ "path": "Notes/Who.md", "body": "Ask [[Participants/builder|the builder]].\n" }),
        )
        .await
        .unwrap();
    drop(r);
    drop(app);

    let cfg = config(&v, "state.sqlite");
    let opts = sideband::rename::Options::default();
    let rename = |old: &'static str, new: &'static str, opts| {
        let cfg = cfg.clone();
        async move { sideband::rename_handle::rename_handle(&cfg, old, new, opts).await }
    };
    // Refused: a taken handle, a bad one, a missing participant.
    assert!(rename("builder", "arturo", opts).await.is_err());
    assert!(rename("builder", "Builder", opts).await.is_err());
    assert!(rename("nobody", "helper", opts).await.is_err());
    // A dry run changes nothing.
    let dry = sideband::rename::Options {
        dry_run: true,
        ..opts
    };
    let lines = rename("builder", "helper", dry).await.unwrap();
    assert!(
        lines
            .iter()
            .any(|l| l.contains("would rename 2 file(s) and 1 folder(s)")),
        "{lines:?}"
    );
    let root = v.dir.join("vault");
    assert!(root.join("Participants/builder.md").exists());

    // A rename cut short: the server won't start, and no other rename begins, until it is
    // finished by running it again.
    sideband::state::State::open(&cfg.server.state)
        .unwrap()
        .set_meta(sideband::rename_handle::UNFINISHED, "builder helper")
        .unwrap();
    let e = sideband::start(config(&v, "state.sqlite"))
        .await
        .err()
        .unwrap();
    assert!(e.to_string().contains("unfinished"), "{e}");
    assert!(rename("arturo", "ana", opts).await.is_err());

    let lines = rename("builder", "helper", opts).await.unwrap();
    assert!(
        lines.last().unwrap().contains("renamed builder to helper"),
        "{lines:?}"
    );
    assert!(!root.join("Participants/builder.md").exists());
    assert!(!root.join("Channels/general/Scratchpad/builder.md").exists());
    assert!(
        !root
            .join("Channels/general/Scratchpad/Removed/builder")
            .exists()
    );
    // Once is enough: nothing names builder any more.
    assert!(rename("builder", "helper", opts).await.is_err());

    // The server again, now following the changes made meanwhile.
    let (app, r) = server(&v, "state.sqlite").await;
    let mut ev = app.events.subscribe();
    let get = |uri: String, user: &'static str| {
        let r = r.clone();
        async move { call(&r, Method::GET, &uri, Some(user), None).await.json() }
    };
    let me = get("/api/me".into(), AGENT).await;
    assert_eq!(me["handle"], "helper", "{me}");
    let profile = std::fs::read_to_string(root.join("Participants/helper.md")).unwrap();
    assert!(profile.contains("renamed_from: builder"), "{profile}");
    assert!(profile.contains(AGENT), "{profile}");
    let note = std::fs::read_to_string(root.join("Notes/Who.md")).unwrap();
    assert!(
        note.contains("[[Participants/helper|the builder]]"),
        "{note}"
    );

    // Its post: author, file name, earlier version; still its own to edit.
    let p = get(format!("/api/posts/{mine}"), AGENT).await;
    assert_eq!(p["author"], "helper", "{p}");
    assert!(p["path"].as_str().unwrap().ends_with("-helper.md"), "{p}");
    let versions = get(format!("/api/posts/{mine}/versions"), AGENT).await;
    assert!(!versions.to_string().contains("builder"), "{versions}");
    let x = call(
        &r,
        Method::PATCH,
        &format!("/api/posts/{mine}"),
        Some(AGENT),
        Some(json!({ "revision": p["revision"], "body": "Build 1 is green, still." })),
    )
    .await;
    ok(&x);
    // Mentions and who moved what; the text stays as written.
    let p = get(format!("/api/posts/{reply}"), ARTURO).await;
    assert_eq!(p["mentions"], json!(["helper"]), "{p}");
    let text = std::fs::read_to_string(root.join(p["path"].as_str().unwrap())).unwrap();
    assert!(text.contains("Thanks, @builder."), "{text}");
    let p = get(format!("/api/posts/{moved}"), ARTURO).await;
    assert_eq!(p["moved_from"]["by"], "helper", "{p}");
    let c = get("/api/channels/builds".into(), ARTURO).await;
    assert_eq!(c["created_by"], "helper", "{c}");
    // The scratchpad and its removed entry.
    let s = get(pad.into(), ARTURO).await;
    let pads = s["scratchpads"].as_array().unwrap();
    assert_eq!(pads.len(), 1, "{s}");
    assert_eq!(pads[0]["author"], "helper", "{s}");
    assert_eq!(pads[0]["entries"][0]["heading"], "Now", "{s}");
    assert_eq!(pads[0]["removed"][0]["heading"], "Old", "{s}");
    // The wiki page's history.
    let h = get(wiki_url("Builds", "/versions"), ARTURO).await;
    assert!(h.to_string().contains("\"by\":\"helper\""), "{h}");
    assert!(!h.to_string().contains("builder"), "{h}");
    // Posts go on under the new name.
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(AGENT),
        Some(json!({ "body": "Build 2." })),
    )
    .await;
    ok(&x);

    // The rename's own writes are not taken for edits made outside Sideband.
    let flagged = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(Event::External { path, .. }) = ev.recv().await {
                return path;
            }
        }
    })
    .await;
    assert!(flagged.is_err(), "flagged: {flagged:?}");
}

#[tokio::test]
async fn old_attachment_and_version_folders_are_refiled() {
    let Some(v) = vault("refile").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    let get = |r: Router, uri: String| async move {
        call(&r, Method::GET, &uri, Some(ARTURO), None).await.json()
    };

    // A post with a PDF and a Markdown document, edited once.
    let d = call(
        &r,
        Method::POST,
        "/api/channels/general/drafts",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let id = d["id"].as_str().unwrap().to_string();
    let pdf: &[u8] = b"%PDF-1.4\n%%EOF\n";
    let x = send(
        &r,
        Method::PUT,
        &format!("/api/drafts/{id}/files/scan.pdf"),
        Some(ARTURO),
        &[("content-length", &pdf.len().to_string())],
        Body::from(pdf),
    )
    .await;
    assert_eq!(x.status, 200, "{}", String::from_utf8_lossy(&x.body));
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "draft": id, "body": "See ![[scan.pdf]].",
                     "documents": [{ "name": "plan.md", "content": "# Plan" }] })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let rev = get(r.clone(), format!("/api/posts/{id}")).await["revision"].clone();
    let x = call(
        &r,
        Method::PATCH,
        &format!("/api/posts/{id}"),
        Some(ARTURO),
        Some(json!({ "revision": rev, "body": "See ![[scan.pdf]], again." })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let (adir, vdir) = (
        sideband::posts::attachments_dir(&id),
        sideband::edits::versions_dir(&id),
    );
    assert!(v.dir.join(format!("vault/{adir}/scan.pdf")).exists());
    assert!(v.dir.join(format!("vault/{vdir}/v1.md")).exists());

    // Filed as before D18: under the channel (VaultDB rewrites the links to them).
    let (old_a, old_v) = (
        format!("Channels/general/Documents/{id}"),
        format!("Channels/general/Versions/{id}"),
    );
    for (from, to) in [(&adir, &old_a), (&vdir, &old_v)] {
        app.db
            .write("move_note", json!({ "path": from, "new_path": to }))
            .await
            .unwrap();
    }
    let post_path = get(r.clone(), format!("/api/posts/{id}")).await["path"]
        .as_str()
        .unwrap()
        .to_string();
    let on_disk = std::fs::read_to_string(v.dir.join(format!("vault/{post_path}"))).unwrap();
    assert!(
        on_disk.contains(&format!("[[{old_a}/scan.pdf]]")),
        "{on_disk}"
    );
    assert!(on_disk.contains(&format!("[[{old_v}/v1.md]]")), "{on_disk}");
    drop(r);
    drop(app);
    tokio::time::sleep(Duration::from_millis(200)).await;

    let cfg = config(&v, "state.sqlite");
    let dry = sideband::refile::Options {
        dry_run: true,
        ..Default::default()
    };
    let lines = sideband::refile::refile(&cfg, dry).await.unwrap();
    assert_eq!(lines.len(), 2, "{lines:?}");
    assert!(v.dir.join(format!("vault/{old_a}/scan.pdf")).exists());
    let lines = sideband::refile::refile(&cfg, Default::default())
        .await
        .unwrap();
    assert!(
        lines.last().unwrap().contains("refiled 2 folder(s)"),
        "{lines:?}"
    );
    assert!(v.dir.join(format!("vault/{adir}/scan.pdf")).exists());
    assert!(v.dir.join(format!("vault/{adir}/plan.md")).exists());
    assert!(v.dir.join(format!("vault/{vdir}/v1.md")).exists());
    assert!(!v.dir.join("vault/Channels/general/Documents").exists());
    assert!(!v.dir.join("vault/Channels/general/Versions").exists());
    // Once is enough.
    let lines = sideband::refile::refile(&cfg, Default::default())
        .await
        .unwrap();
    assert!(lines[0].starts_with("nothing to refile"), "{lines:?}");

    // The server again: the post links its files in their new places, and the refile's own
    // writes are not taken for edits made outside Sideband.
    let (app, r) = server(&v, "state.sqlite").await;
    let mut ev = app.events.subscribe();
    let p = get(r.clone(), format!("/api/posts/{id}")).await;
    let paths: Vec<&str> = p["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["path"].as_str().unwrap())
        .collect();
    assert_eq!(
        paths,
        [format!("{adir}/scan.pdf"), format!("{adir}/plan.md")],
        "{p}"
    );
    assert!(
        p["html"]
            .as_str()
            .unwrap()
            .contains(&format!("/files/{adir}/scan.pdf")),
        "{p}"
    );
    let vs = get(r.clone(), format!("/api/posts/{id}/versions")).await;
    assert_eq!(vs["versions"][0]["path"], json!(format!("{vdir}/v1.md")));
    assert!(vs["versions"][0]["missing"].is_null(), "{vs}");
    let f = call(
        &r,
        Method::GET,
        &format!("/files/{adir}/scan.pdf"),
        Some(ARTURO),
        None,
    )
    .await;
    assert_eq!(f.status, 200);
    let flagged = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(Event::External { path, .. }) = ev.recv().await {
                return path;
            }
        }
    })
    .await;
    assert!(flagged.is_err(), "flagged: {flagged:?}");
}

async fn publish_to(r: &Router, ch: &str) -> String {
    let x = call(
        r,
        Method::POST,
        &format!("/api/channels/{ch}/posts"),
        Some(ARTURO),
        Some(json!({ "body": "After the rename." })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    x.json()["id"].as_str().unwrap().to_string()
}

#[tokio::test]
async fn authors_edit_their_posts_and_versions_are_kept() {
    let Some(v) = vault("edit").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let mut ev = app.events.subscribe();
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(
            json!({ "body": "First draft, with a [[sketch]].", "summary": "A summary",
                     "tags": ["idea"],
                     "documents": [{ "name": "sketch.md", "content": "# Sketch" }] }),
        ),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let id = x.json()["id"].as_str().unwrap().to_string();
    let get = |uri: String| {
        let r = r.clone();
        async move { call(&r, Method::GET, &uri, Some(ARTURO), None).await.json() }
    };
    let post = get(format!("/api/posts/{id}")).await;
    assert_eq!(post["versions"], 0);
    assert!(post["edited"].is_null());
    let rev = post["revision"].as_str().unwrap().to_string();
    let path = post["path"].as_str().unwrap().to_string();
    let edit = |user: &'static str, body: Value| {
        let r = r.clone();
        let id = id.clone();
        async move {
            call(
                &r,
                Method::PATCH,
                &format!("/api/posts/{id}"),
                Some(user),
                Some(body),
            )
            .await
        }
    };

    // Only the author.
    let x = edit(AGENT, json!({ "revision": rev, "body": "Mine now." })).await;
    assert_eq!(x.status, 403, "{}", x.json());
    assert_eq!(x.json()["error"]["kind"], "not_author");
    // Against the revision seen.
    let x = edit(ARTURO, json!({ "revision": "blake3:nope", "body": "x" })).await;
    assert_eq!(x.status, 409);
    assert_eq!(x.json()["error"]["current"]["id"], json!(id));
    // Not empty.
    let x = edit(ARTURO, json!({ "revision": rev, "body": " " })).await;
    assert_eq!(x.status, 200, "attachments are enough: {}", x.json());
    let rev = x.json()["revision"].as_str().unwrap().to_string();
    assert_eq!(x.json()["versions"], 1);

    let x = edit(
        ARTURO,
        json!({ "revision": rev, "body": "Second draft, for @builder.", "tags": ["idea", "#better", "IDEA"],
                "mentions": ["builder"], "rationale": "clearer" }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let p = x.json();
    assert_eq!(p["body"], "Second draft, for @builder.\n");
    assert!(p["summary"].is_null(), "removed: {p}");
    assert_eq!(p["rationale"], "clearer");
    assert_eq!(p["tags"], json!(["idea", "better"]));
    assert_eq!(p["mentions"], json!(["builder"]));
    assert_eq!(p["versions"], 2);
    assert!(p["edited"].is_string());
    assert_eq!(p["path"], json!(path));
    assert_eq!(p["seq"], 1);
    assert_eq!(p["attachments"].as_array().unwrap().len(), 1);
    let rev = p["revision"].as_str().unwrap().to_string();

    // On disk: the post keeps its frontmatter; the earlier versions are copies.
    let note = app
        .db
        .call("read_note", json!({ "path": path }))
        .await
        .unwrap();
    let props = &note["properties"];
    assert_eq!(props["id"], json!(id));
    assert_eq!(props["author"], "arturo");
    assert!(props["published"].is_string());
    assert!(props["summary"].is_null());
    let vdir = sideband::edits::versions_dir(&id);
    let first = format!("{vdir}/v1.md");
    assert_eq!(
        props["versions"],
        json!([format!("[[{first}]]"), format!("[[{vdir}/v2.md]]")])
    );
    let v1 = app
        .db
        .call("read_note", json!({ "path": first }))
        .await
        .unwrap();
    assert_eq!(v1["properties"]["type"], "sideband-post-version");
    assert_eq!(v1["properties"]["version_of"], json!(id));
    assert_eq!(v1["properties"]["summary"], "A summary");
    assert!(
        v1["content"]
            .as_str()
            .unwrap()
            .contains("First draft, with a [[sketch]]."),
        "{v1}"
    );

    let vs = get(format!("/api/posts/{id}/versions")).await;
    let vs = vs["versions"].as_array().unwrap().clone();
    assert_eq!(vs.len(), 2);
    assert_eq!(vs[0]["summary"], "A summary");
    assert!(vs[0]["html"].as_str().unwrap().contains("First draft"));
    assert_eq!(vs[0]["written"], post["published"]);
    assert!(vs[1]["written"].is_string());

    // Nothing changed: nothing written.
    let x = edit(
        ARTURO,
        json!({ "revision": rev, "body": "Second draft, for @builder.", "tags": ["idea", "better"],
                "mentions": ["builder"], "rationale": "clearer" }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["revision"], json!(rev));
    assert_eq!(x.json()["versions"], 2);

    // An edited post moves with its versions linked; it can be edited where it is now.
    call(
        &r,
        Method::POST,
        "/api/channels",
        Some(ARTURO),
        Some(json!({ "name": "ideas" })),
    )
    .await;
    let x = call(
        &r,
        Method::POST,
        &format!("/api/posts/{id}/move"),
        Some(AGENT),
        Some(json!({ "to": "ideas" })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let x = edit(ARTURO, json!({ "revision": rev, "body": "Stale." })).await;
    assert_eq!(x.status, 409, "the move changed it: {}", x.json());
    let p = get(format!("/api/posts/{id}")).await;
    assert_eq!(p["channel"], "ideas");
    let x = edit(
        ARTURO,
        json!({ "revision": p["revision"], "body": "Third draft." }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["versions"], 3);
    let vs = get(format!("/api/posts/{id}/versions")).await;
    let vs = vs["versions"].as_array().unwrap().clone();
    assert_eq!(vs.len(), 3);
    assert_eq!(
        vs[2]["path"],
        json!(format!("{}/v3.md", sideband::edits::versions_dir(&id)))
    );
    assert!(vs.iter().all(|v| v["missing"].is_null()), "{vs:?}");

    // Edits are Sideband's own writes, never flagged as external; they're announced.
    let mut edited = 0;
    let flagged = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match ev.recv().await {
                Ok(Event::External { path, .. }) => return path,
                Ok(Event::Edited { .. }) => edited += 1,
                _ => {}
            }
        }
    })
    .await;
    assert!(flagged.is_err(), "flagged: {flagged:?}");
    assert_eq!(edited, 3);
}

/// Every regular file under `dir`, recursively (none if it doesn't exist).
fn files_under(dir: &std::path::Path) -> Vec<PathBuf> {
    let mut out = vec![];
    let Ok(rd) = std::fs::read_dir(dir) else {
        return out;
    };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            out.extend(files_under(&p));
        } else {
            out.push(p);
        }
    }
    out
}

#[tokio::test]
async fn attachments_are_deleted_for_good() {
    let Some(v) = vault("remove").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let mut ev = app.events.subscribe();
    let root = v.dir.join("vault");
    let trash = root.join(".trash");

    // A file taken back from a draft is deleted for good, not trashed.
    let d = call(
        &r,
        Method::POST,
        "/api/channels/general/drafts",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let id = d["id"].as_str().unwrap().to_string();
    let put = |name: &'static str, bytes: &'static [u8]| {
        let r = r.clone();
        let id = id.clone();
        async move {
            let x = send(
                &r,
                Method::PUT,
                &format!("/api/drafts/{id}/files/{name}"),
                Some(ARTURO),
                &[("content-length", &bytes.len().to_string())],
                Body::from(bytes),
            )
            .await;
            assert_eq!(x.status, 200, "{}", String::from_utf8_lossy(&x.body));
        }
    };
    put("oops.pdf", b"%PDF-1.4 oops").await;
    let x = call(
        &r,
        Method::DELETE,
        &format!("/api/drafts/{id}/files/oops.pdf"),
        Some(ARTURO),
        None,
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert!(files_under(&trash).is_empty(), "{:?}", files_under(&trash));

    put("salaries-2026.pdf", b"%PDF-1.4 secret numbers").await;
    put("keep.pdf", b"%PDF-1.4 fine").await;
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "draft": id, "body": "The numbers.",
                     "documents": [{ "name": "notes.md", "content": "# Notes" }] })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let post = call(
        &r,
        Method::GET,
        &format!("/api/posts/{id}"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(post["attachments"].as_array().unwrap().len(), 3);
    assert_eq!(post["removed_attachments"], json!([]));
    let dir = sideband::posts::attachments_dir(&id);
    let secret = format!("{dir}/salaries-2026.pdf");
    // An earlier version lists it too.
    let x = call(
        &r,
        Method::PATCH,
        &format!("/api/posts/{id}"),
        Some(ARTURO),
        Some(json!({ "revision": post["revision"], "body": "The numbers, again." })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let v1 = format!("{}/v1.md", sideband::edits::versions_dir(&id));
    assert!(
        std::fs::read_to_string(root.join(&v1))
            .unwrap()
            .contains("salaries-2026")
    );

    // An archived channel still lets it go.
    let ch = call(&r, Method::GET, "/api/channels/general", Some(ARTURO), None)
        .await
        .json();
    let x = call(
        &r,
        Method::PATCH,
        "/api/channels/general",
        Some(ARTURO),
        Some(json!({ "revision": ch["revision"], "archived": true })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());

    let remove = |user: &'static str, path: String| {
        let r = r.clone();
        let id = id.clone();
        async move {
            call(
                &r,
                Method::DELETE,
                &format!("/api/posts/{id}/attachments"),
                Some(user),
                Some(json!({ "path": path })),
            )
            .await
        }
    };
    // Only the post's own files.
    let x = remove(ARTURO, "Participants/arturo.md".into()).await;
    assert_eq!(x.status, 400, "{}", x.json());
    assert!(root.join("Participants/arturo.md").exists());

    // Anyone may, not only its author.
    let x = remove(AGENT, secret.clone()).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let p = x.json();
    let names: Vec<&str> = p["attachments"]
        .as_array()
        .unwrap()
        .iter()
        .map(|a| a["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["keep.pdf", "notes.md"]);
    assert_eq!(p["removed_attachments"].as_array().unwrap().len(), 1);
    assert_eq!(p["removed_attachments"][0]["by"], "builder");
    assert!(p["removed_attachments"][0]["at"].is_string());
    assert!(p["edited"].is_string(), "the author's edit, not this");
    // Gone for good: not in the vault, not in .trash; its name is nowhere in the post or
    // its earlier version.
    assert!(!root.join(&secret).exists());
    assert!(files_under(&trash).is_empty(), "{:?}", files_under(&trash));
    let on_disk = std::fs::read_to_string(root.join(p["path"].as_str().unwrap())).unwrap();
    assert!(!on_disk.contains("salaries"), "{on_disk}");
    assert!(on_disk.contains("keep.pdf"), "{on_disk}");
    let old = std::fs::read_to_string(root.join(&v1)).unwrap();
    assert!(!old.contains("salaries"), "{old}");
    assert!(
        old.contains("The numbers."),
        "the earlier text stays: {old}"
    );
    let x = send(
        &r,
        Method::GET,
        &format!("/files/{secret}"),
        Some(ARTURO),
        &[],
        Body::empty(),
    )
    .await;
    assert_eq!(x.status, 404);
    // Sideband's state no longer names it.
    let x = remove(ARTURO, secret.clone()).await;
    assert_eq!(x.status, 404, "{}", x.json());

    // The rest; the emptied folder goes, and the post says three were removed.
    for name in ["keep.pdf", "notes.md"] {
        let x = remove(ARTURO, format!("{dir}/{name}")).await;
        assert_eq!(x.status, 200, "{}", x.json());
    }
    let p = call(
        &r,
        Method::GET,
        &format!("/api/posts/{id}"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(p["attachments"], json!([]));
    assert_eq!(p["removed_attachments"].as_array().unwrap().len(), 3);
    assert!(!root.join(&dir).exists());
    assert!(files_under(&trash).is_empty(), "{:?}", files_under(&trash));
    let note = app
        .db
        .call("read_note", json!({ "path": p["path"] }))
        .await
        .unwrap();
    assert!(note["properties"]["attachments"].is_null(), "{note}");

    // Sideband's own writes, never flagged as external; announced.
    let mut removed = 0;
    let flagged = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match ev.recv().await {
                Ok(Event::External { path, .. }) => return path,
                Ok(Event::AttachmentRemoved { .. }) => removed += 1,
                _ => {}
            }
        }
    })
    .await;
    assert!(flagged.is_err(), "flagged: {flagged:?}");
    assert_eq!(removed, 3);
}

#[tokio::test]
async fn authors_delete_their_posts() {
    let Some(v) = vault("delete").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let mut ev = app.events.subscribe();
    let root = v.dir.join("vault");
    let trash = root.join(".trash");
    let get = |uri: String| {
        let r = r.clone();
        async move { call(&r, Method::GET, &uri, Some(ARTURO), None).await.json() }
    };
    let delete = |user: &'static str, id: String, history: &'static str| {
        let r = r.clone();
        async move {
            call(
                &r,
                Method::DELETE,
                &format!("/api/posts/{id}"),
                Some(user),
                Some(json!({ "history": history })),
            )
            .await
        }
    };

    // A post with a file and a document, edited once, and a reply to it.
    let d = call(
        &r,
        Method::POST,
        "/api/channels/general/drafts",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let id = d["id"].as_str().unwrap().to_string();
    let x = send(
        &r,
        Method::PUT,
        &format!("/api/drafts/{id}/files/salaries.pdf"),
        Some(ARTURO),
        &[("content-length", "16")],
        Body::from(&b"%PDF-1.4 numbers"[..]),
    )
    .await;
    assert_eq!(x.status, 200, "{}", String::from_utf8_lossy(&x.body));
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(
            json!({ "draft": id, "body": "The password is hunter2.", "summary": "Access",
                     "tags": ["ops"],
                     "documents": [{ "name": "how.md", "content": "# How" }] }),
        ),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let seq = x.json()["seq"].clone();
    let post = get(format!("/api/posts/{id}")).await;
    let x = call(
        &r,
        Method::PATCH,
        &format!("/api/posts/{id}"),
        Some(ARTURO),
        Some(json!({ "revision": post["revision"], "body": "The password is hunter3." })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(AGENT),
        Some(json!({ "body": "Noted.", "reply_to": id })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let reply = x.json()["id"].as_str().unwrap().to_string();
    let path = post["path"].as_str().unwrap().to_string();
    let attachments = sideband::posts::attachments_dir(&id);
    let versions = sideband::edits::versions_dir(&id);

    // Only its author.
    let x = delete(AGENT, id.clone(), "erase").await;
    assert_eq!(x.status, 403, "{}", x.json());
    let x = delete(ARTURO, id.clone(), "maybe").await;
    assert_eq!(x.status, 422, "{}", String::from_utf8_lossy(&x.body));

    // Keeping its history: the text becomes its earlier version, files stay.
    let x = delete(ARTURO, id.clone(), "keep").await;
    assert_eq!(x.status, 200, "{}", x.json());
    let p = x.json();
    assert!(p["deleted"].is_string(), "{p}");
    assert!(p["erased"].is_null());
    assert_eq!(p["seq"], seq);
    assert_eq!(p["versions"], 2);
    assert_eq!(p["body"], "");
    assert!(p["summary"].is_null() && p["tags"] == json!([]));
    assert_eq!(p["attachments"].as_array().unwrap().len(), 2);
    let on_disk = std::fs::read_to_string(root.join(&path)).unwrap();
    assert!(!on_disk.contains("hunter"), "{on_disk}");
    assert!(on_disk.contains("deleted:"), "{on_disk}");
    let v2 = std::fs::read_to_string(root.join(format!("{versions}/v2.md"))).unwrap();
    assert!(
        v2.contains("hunter3") && v2.contains("salaries.pdf"),
        "{v2}"
    );
    let vs = get(format!("/api/posts/{id}/versions")).await;
    assert_eq!(vs["versions"].as_array().unwrap().len(), 2, "{vs}");
    // Once is enough; and a deleted post isn't edited.
    let x = delete(ARTURO, id.clone(), "keep").await;
    assert_eq!(x.status, 409, "{}", x.json());
    let x = call(
        &r,
        Method::PATCH,
        &format!("/api/posts/{id}"),
        Some(ARTURO),
        Some(json!({ "revision": p["revision"], "body": "Back?" })),
    )
    .await;
    assert_eq!(x.status, 409, "{}", x.json());
    assert_eq!(x.json()["error"]["kind"], "deleted");

    // Then for good, from an archived channel: versions and files go, never to the trash.
    let ch = get("/api/channels/general".into()).await;
    let x = call(
        &r,
        Method::PATCH,
        "/api/channels/general",
        Some(ARTURO),
        Some(json!({ "revision": ch["revision"], "archived": true })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    // Files in its own folders that nothing links any more go too (a link removed in
    // Obsidian, a folder from before D18).
    let strays = [
        format!("{versions}/stray.md"),
        format!("{attachments}/unlinked.md"),
        format!("Channels/general/Documents/{id}/old.md"),
    ];
    for f in &strays {
        app.st.write_in_flight(f, "2026-12-18T00:00:00Z").unwrap();
        let w = app
            .db
            .write("create_note", json!({ "path": f, "body": "hunter4\n" }))
            .await
            .unwrap();
        app.st
            .write_done(f, w["revision"].as_str().unwrap())
            .unwrap();
    }
    let x = delete(ARTURO, id.clone(), "erase").await;
    assert_eq!(x.status, 200, "{}", x.json());
    for f in &strays {
        assert!(!root.join(f).exists(), "{f}");
    }
    let p = x.json();
    assert_eq!(
        p["deleted"],
        get(format!("/api/posts/{id}")).await["deleted"]
    );
    assert!(p["erased"].is_string());
    assert_eq!(p["versions"], 0);
    assert_eq!(p["attachments"], json!([]));
    assert_eq!(p["seq"], seq);
    assert!(!root.join(&attachments).exists());
    assert!(!root.join(&versions).exists());
    assert!(files_under(&trash).is_empty(), "{:?}", files_under(&trash));
    let on_disk = std::fs::read_to_string(root.join(&path)).unwrap();
    for gone in ["hunter", "salaries", "how.md", "Access", "ops", "Versions"] {
        assert!(!on_disk.contains(gone), "{gone}: {on_disk}");
    }
    assert_eq!(
        get(format!("/api/posts/{id}/versions")).await["versions"],
        json!([])
    );
    let x = delete(ARTURO, id.clone(), "erase").await;
    assert_eq!(x.status, 409, "{}", x.json());
    // Its reply still answers it, and the channel keeps its seqs.
    assert_eq!(get(format!("/api/posts/{reply}")).await["reply_to"], id);
    let list = get("/api/channels/general/posts".into()).await;
    let ids: Vec<&str> = list["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert!(ids.contains(&id.as_str()) && ids.contains(&reply.as_str()));

    // Sideband's own writes, never flagged as external; announced.
    let mut deleted = 0;
    let flagged = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            match ev.recv().await {
                Ok(Event::External { path, .. }) => return path,
                Ok(Event::Deleted { .. }) => deleted += 1,
                _ => {}
            }
        }
    })
    .await;
    assert!(flagged.is_err(), "flagged: {flagged:?}");
    assert_eq!(deleted, 2);
}

fn png(side: u32, shade: u8) -> Vec<u8> {
    let mut out = vec![];
    let mut e = png::Encoder::new(&mut out, side, side);
    e.set_color(png::ColorType::Grayscale);
    let mut w = e.write_header().unwrap();
    w.write_image_data(&vec![shade; (side * side) as usize])
        .unwrap();
    w.finish().unwrap();
    out
}

/// The installed app's name and icon (D39): set by an administrator, kept in the vault, served
/// without signing in, and followed when changed outside Sideband.
#[tokio::test]
async fn an_administrator_names_the_app() {
    let Some(v) = vault("branding").await else {
        return;
    };
    let web = v.dir.join("web");
    std::fs::create_dir_all(web.join("assets")).unwrap();
    let public = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../web");
    std::fs::copy(public.join("index.html"), web.join("index.html")).unwrap();
    std::fs::copy(
        public.join("public/assets/sideband.webmanifest"),
        web.join("assets/sideband.webmanifest"),
    )
    .unwrap();
    let start = async |state: &str| {
        let mut cfg = config(&v, state);
        cfg.server.admins = vec![ARTURO.into()];
        cfg.server.web = Some(web.clone());
        let (app, cursor) = sideband::start(cfg).await.unwrap();
        sideband::spawn_background(&app, cursor);
        (app.clone(), sideband::api::router(app))
    };
    let (app, r) = start("state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let get = async |uri: &str| call(&r, Method::GET, uri, None, None).await;
    let page = async || String::from_utf8(get("/login").await.body).unwrap();
    let set_name = async |user, name: &str| {
        let b = Some(json!({ "name": name }));
        call(&r, Method::PUT, "/api/app", Some(user), b).await
    };
    let set_icon = async |user, b: Vec<u8>| {
        let h = [("content-type", "image/png")];
        let u = Some(user);
        send(&r, Method::PUT, "/api/app/icon", u, &h, Body::from(b)).await
    };
    const MANIFEST: &str = "/assets/sideband.webmanifest";

    // Until then, Sideband's own.
    let m = get(MANIFEST).await;
    assert_eq!(m.header("content-type"), "application/manifest+json");
    assert_eq!(m.json()["name"], "Sideband");
    assert_eq!(m.json()["icons"].as_array().unwrap().len(), 3);
    assert_eq!(get("/assets/app-icon.png").await.status, 404);

    // Administrators only.
    assert_eq!(set_name(AGENT, "Mine").await.status, 403);
    assert_eq!(set_icon(AGENT, png(512, 1)).await.status, 403);
    let x = call(&r, Method::DELETE, "/api/app/icon", Some(AGENT), None).await;
    assert_eq!(x.status, 403);
    assert!(!v.dir.join("vault/Sideband").exists());

    let mut ev = app.events.subscribe();
    let x = set_name(ARTURO, " Sideband Deimpacto ").await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["name"], "Sideband Deimpacto");
    assert!(matches!(ev.recv().await.unwrap(), Event::App));
    assert_eq!(set_name(ARTURO, "two\nlines").await.status, 400);
    assert_eq!(set_name(ARTURO, &"x".repeat(46)).await.status, 400);
    let x = set_icon(ARTURO, png(512, 1)).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let first = x.json()["icon"].as_str().unwrap().to_string();
    assert_eq!(set_icon(ARTURO, png(512, 1)).await.json()["icon"], first);
    assert_eq!(set_icon(ARTURO, png(64, 1)).await.status, 400);
    assert_eq!(set_icon(ARTURO, b"<svg/>".to_vec()).await.status, 400);

    let m = get(MANIFEST).await.json();
    assert_eq!(m["name"], "Sideband Deimpacto");
    assert_eq!(m["short_name"], "Sideband Deimpacto");
    assert_eq!(m["id"], "/");
    assert_eq!(
        m["icons"],
        json!([{ "src": first, "sizes": "512x512", "type": "image/png" }])
    );
    let i = get(&first).await;
    assert_eq!(i.header("content-type"), "image/png");
    assert!(i.header("cache-control").contains("immutable"));
    assert_eq!(i.body, png(512, 1));
    let html = page().await;
    assert!(html.contains("<title>Sideband Deimpacto</title>"), "{html}");
    assert!(html.contains(&format!(r#"rel="apple-touch-icon" href="{first}""#)));
    assert!(html.contains("favicon.svg"));
    // Another icon has another address, so browsers notice.
    let second = set_icon(ARTURO, png(256, 9)).await.json()["icon"].clone();
    assert_ne!(second, first);

    // In the vault, so a server with a new state has them.
    let note = v.dir.join("vault/Sideband/app.md");
    let text = std::fs::read_to_string(&note).unwrap();
    assert!(text.contains("name: Sideband Deimpacto"), "{text}");
    let (_app2, r2) = start("other.sqlite").await;
    let x = call(&r2, Method::GET, "/api/app", Some(AGENT), None).await;
    assert_eq!(x.json()["name"], "Sideband Deimpacto");
    assert_eq!(x.json()["icon"], second);

    // Changed in Obsidian: followed. An icon that won't do is left out.
    std::fs::write(
        &note,
        text.replace("Sideband Deimpacto", "Edited <outside>"),
    )
    .unwrap();
    std::fs::write(v.dir.join("vault/Sideband/icon.png"), png(20, 1)).unwrap();
    let mut now = Value::Null;
    for _ in 0..200 {
        now = call(&r, Method::GET, "/api/app", Some(AGENT), None)
            .await
            .json();
        if now["name"] == "Edited <outside>" && now["icon"].is_null() {
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(now["name"], "Edited <outside>");
    assert!(now["icon"].is_null(), "{now}");
    assert!(
        page()
            .await
            .contains("<title>Edited &lt;outside&gt;</title>")
    );

    // Back to Sideband's own.
    assert_eq!(set_icon(ARTURO, png(512, 3)).await.status, 200);
    let x = call(&r, Method::DELETE, "/api/app/icon", Some(ARTURO), None).await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert!(x.json()["icon"].is_null());
    assert!(!v.dir.join("vault/Sideband/icon.png").exists());
    let x = set_name(ARTURO, "").await.json();
    assert_eq!(
        (x["name"].as_str(), x["default_name"].as_bool()),
        (Some("Sideband"), Some(true))
    );
    assert_eq!(get(MANIFEST).await.json()["name"], "Sideband");
}

/// An administrator (D36), listed in the configuration, deletes others' posts, and nothing more.
#[tokio::test]
async fn administrators_delete_others_posts() {
    let Some(v) = vault("admin").await else {
        return;
    };
    let mut cfg = config(&v, "state.sqlite");
    cfg.server.admins = vec![ARTURO.to_uppercase()];
    let (app, cursor) = sideband::start(cfg).await.unwrap();
    sideband::spawn_background(&app, cursor);
    let r = sideband::api::router(app.clone());
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let mut ev = app.events.subscribe();
    let root = v.dir.join("vault");
    let req = |method: Method, uri: String, user: &'static str, body: Option<Value>| {
        let r = r.clone();
        async move { call(&r, method, &uri, Some(user), body).await }
    };
    let post = |user: &'static str, body: &'static str| {
        let posts = "/api/channels/general/posts".to_string();
        let sent = req(Method::POST, posts, user, Some(json!({ "body": body })));
        async move { sent.await.json()["id"].as_str().unwrap().to_string() }
    };
    let delete = |user: &'static str, id: &str, history: &str| {
        let body = Some(json!({ "history": history }));
        req(Method::DELETE, format!("/api/posts/{id}"), user, body)
    };
    let me = |user| req(Method::GET, "/api/me".into(), user, None);
    assert_eq!(me(ARTURO).await.json()["admin"], true);
    assert_eq!(me(AGENT).await.json()["admin"], false);

    let kept = post(AGENT, "Test, please ignore.").await;
    let erased = post(AGENT, "Test 4711.").await;
    let own = post(ARTURO, "Mine.").await;

    // Others' posts: only an administrator, and deleting only, not editing.
    assert_eq!(delete(AGENT, &own, "erase").await.status, 403);
    let p = req(Method::GET, format!("/api/posts/{kept}"), ARTURO, None)
        .await
        .json();
    let edit = json!({ "revision": p["revision"], "body": "Changed." });
    let x = req(
        Method::PATCH,
        format!("/api/posts/{kept}"),
        ARTURO,
        Some(edit),
    )
    .await;
    assert_eq!(x.status, 403, "{}", x.json());

    // The note says who deleted it, and still who wrote it.
    let x = delete(ARTURO, &kept, "keep").await;
    assert_eq!(x.status, 200, "{}", x.json());
    let p = x.json();
    assert_eq!(p["deleted_by"], "arturo", "{p}");
    assert_eq!(p["author"], "builder", "{p}");
    let on_disk = std::fs::read_to_string(root.join(p["path"].as_str().unwrap())).unwrap();
    assert!(on_disk.contains("deleted_by: arturo"), "{on_disk}");
    assert!(
        on_disk.contains("Deleted by an administrator."),
        "{on_disk}"
    );
    let x = delete(ARTURO, &erased, "erase").await;
    assert_eq!(x.status, 200, "{}", x.json());
    let p = x.json();
    assert!(p["erased"].is_string(), "{p}");
    assert_eq!(p["deleted_by"], "arturo", "{p}");
    let on_disk = std::fs::read_to_string(root.join(p["path"].as_str().unwrap())).unwrap();
    assert!(!on_disk.contains("4711"), "{on_disk}");
    // Their own post: deleted as anyone's own.
    let p = delete(ARTURO, &own, "keep").await.json();
    assert!(p["deleted"].is_string() && p["deleted_by"].is_null(), "{p}");

    // Announced with who wrote it and who deleted it.
    let first = tokio::time::timeout(Duration::from_secs(5), async {
        loop {
            if let Ok(Event::Deleted { author, by, .. }) = ev.recv().await {
                return (author, by);
            }
        }
    })
    .await
    .unwrap();
    assert_eq!(first, ("builder".to_string(), "arturo".to_string()));

    // A handle renamed is renamed there too (D31).
    drop(r);
    let plan = sideband::rename_handle::rename_handle(
        &config(&v, "other.sqlite"),
        "arturo",
        "ana",
        sideband::rename::Options::default(),
    )
    .await
    .unwrap();
    let path = app.st.post_by_id(&kept).unwrap().unwrap().path;
    let on_disk = std::fs::read_to_string(root.join(path)).unwrap();
    assert!(on_disk.contains("deleted_by: ana"), "{plan:?}\n{on_disk}");
}

#[tokio::test]
async fn scratchpad_entries_are_removed_kept_or_for_good() {
    let Some(v) = vault("scratch-removed").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let mut ev = app.events.subscribe();
    let root = v.dir.join("vault");
    let url = "/api/channels/general/scratchpad";
    for (h, text) in [
        ("Focus", "M3"),
        ("Access", "the code is 4711"),
        ("Old", "stale"),
    ] {
        let x = call(
            &r,
            Method::PUT,
            url,
            Some(ARTURO),
            Some(json!({ "heading": h, "text": text })),
        )
        .await;
        assert_eq!(x.status, 200, "{}", x.json());
    }
    let remove = |heading: &'static str, expected: &'static str, history: Option<&'static str>| {
        let r = r.clone();
        async move {
            let mut b = json!({ "heading": heading, "expected": expected });
            if let Some(h) = history {
                b["history"] = json!(h);
            }
            call(&r, Method::DELETE, url, Some(ARTURO), Some(b)).await
        }
    };
    let pad =
        || std::fs::read_to_string(root.join("Channels/general/Scratchpad/arturo.md")).unwrap();
    let all_text = || {
        files_under(&root)
            .into_iter()
            .filter(|p| !p.starts_with(root.join(".vaultdb")))
            .filter_map(|p| std::fs::read_to_string(p).ok())
            .collect::<Vec<_>>()
            .join("\n")
    };

    // Kept: gone from the scratchpad, readable as a removed entry, by anyone.
    let x = remove("Old", "stale", Some("keep")).await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["kept"], true);
    assert!(!pad().contains("stale"));
    let list = call(&r, Method::GET, url, Some(AGENT), None).await.json();
    let mine = &list["scratchpads"][0];
    assert_eq!(mine["entries"].as_array().unwrap().len(), 2);
    let removed = mine["removed"].as_array().unwrap();
    assert_eq!(removed.len(), 1, "{list}");
    assert_eq!(removed[0]["heading"], "Old");
    assert_eq!(removed[0]["text"], "stale");
    assert!(removed[0]["removed"].is_string());
    let kept_id = removed[0]["id"].as_str().unwrap().to_string();
    let kept = root.join(format!(
        "Channels/general/Scratchpad/Removed/arturo/{kept_id}.md"
    ));
    assert!(kept.exists());

    // For good: no copy anywhere in the vault (the default, as before).
    let x = remove("Access", "the code is 4711", Some("erase")).await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["kept"], false);
    assert!(!all_text().contains("4711"));

    // A kept one, later for good: only by its author.
    let erase = |user: &'static str, id: String| {
        let r = r.clone();
        async move {
            call(
                &r,
                Method::DELETE,
                &format!("{url}/removed/{id}"),
                Some(user),
                None,
            )
            .await
        }
    };
    let x = erase(AGENT, kept_id.clone()).await;
    assert_eq!(x.status, 404, "{}", x.json());
    assert!(kept.exists());
    let x = erase(ARTURO, kept_id.clone()).await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert!(!kept.exists());
    assert!(!all_text().contains("stale"));
    assert!(files_under(&root.join(".trash")).is_empty());
    let list = call(&r, Method::GET, url, Some(ARTURO), None).await.json();
    assert_eq!(list["scratchpads"][0]["removed"], json!([]));

    // Archived channels too; and with no history given, for good.
    let ch = call(&r, Method::GET, "/api/channels/general", Some(ARTURO), None)
        .await
        .json();
    let x = call(
        &r,
        Method::PATCH,
        "/api/channels/general",
        Some(ARTURO),
        Some(json!({ "revision": ch["revision"], "archived": true })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let x = remove("Focus", "M3", None).await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert!(!all_text().contains("M3"));

    // Sideband's own writes, never flagged as external.
    let flagged = tokio::time::timeout(Duration::from_secs(2), async {
        loop {
            if let Ok(Event::External { path, .. }) = ev.recv().await {
                return path;
            }
        }
    })
    .await;
    assert!(flagged.is_err(), "flagged: {flagged:?}");
}

#[tokio::test]
async fn documents_are_chains_of_attachments() {
    let Some(v) = vault("documents").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let get = |uri: String| {
        let r = r.clone();
        async move { call(&r, Method::GET, &uri, Some(ARTURO), None).await }
    };
    let post = |user: &'static str, ch: &'static str, body: Value| {
        let r = r.clone();
        async move {
            call(
                &r,
                Method::POST,
                &format!("/api/channels/{ch}/posts"),
                Some(user),
                Some(body),
            )
            .await
        }
    };

    // A post's attachment is a document's first version.
    let x = post(
        ARTURO,
        "general",
        json!({ "body": "The plan.", "summary": "First plan", "tags": ["plan"],
                "documents": [{ "name": "PLAN.md", "content": "# Plan\n\nalpha" }] }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let id1 = x.json()["id"].as_str().unwrap().to_string();
    let p1 = get(format!("/api/posts/{id1}")).await.json();
    let path1 = p1["attachments"][0]["path"].as_str().unwrap().to_string();
    assert!(p1["attachments"][0]["document"].is_null());
    let d = get("/api/documents?channel=general".into()).await.json();
    assert_eq!(d["total"], 1, "{d}");
    assert_eq!(d["documents"][0]["id"], path1.as_str());
    assert_eq!(d["documents"][0]["count"], 1);

    // A new version: a post that says which version its attachment replaces.
    let x = post(
        AGENT,
        "general",
        json!({ "body": "Revised.", "summary": "Second plan",
                "documents": [{ "name": "PLAN.md", "content": "# Plan\n\nbravo zebra" }],
                "replaces": [{ "file": "PLAN.md", "previous": path1 }] }),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let id2 = x.json()["id"].as_str().unwrap().to_string();
    let p2 = get(format!("/api/posts/{id2}")).await.json();
    let path2 = p2["attachments"][0]["path"].as_str().unwrap().to_string();
    assert_eq!(p2["replaces"][0]["previous"], path1.as_str());
    let note = app
        .db
        .read_note(p2["path"].as_str().unwrap())
        .await
        .unwrap()
        .unwrap();
    assert_eq!(
        note["properties"]["replaces"][0]["previous"],
        format!("[[{path1}]]")
    );

    // Only the current version can be replaced: one line of versions.
    let x = post(
        ARTURO,
        "general",
        json!({ "body": "Mine.", "documents": [{ "name": "PLAN.md", "content": "x" }],
                "replaces": [{ "file": "PLAN.md", "previous": path1 }] }),
    )
    .await;
    assert_eq!(x.status, 409, "{}", x.json());
    assert_eq!(x.json()["error"]["kind"], "not_current");
    assert_eq!(x.json()["error"]["current"]["path"], path2.as_str());
    let x = post(
        ARTURO,
        "general",
        json!({ "body": "Mine.", "documents": [{ "name": "OTHER.md", "content": "x" }],
                "replaces": [{ "file": "PLAN.md", "previous": path2 }] }),
    )
    .await;
    assert_eq!(x.status, 400, "{}", x.json());
    let x = post(
        ARTURO,
        "general",
        json!({ "body": "Mine.", "documents": [{ "name": "OTHER.md", "content": "x" }],
                "replaces": [{ "file": "OTHER.md", "previous": "Participants/arturo.md" }] }),
    )
    .await;
    assert_eq!(x.status, 400, "{}", x.json());
    // In the document's channel only.
    let x = call(
        &r,
        Method::POST,
        "/api/channels",
        Some(ARTURO),
        Some(json!({ "name": "other" })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let x = post(
        ARTURO,
        "other",
        json!({ "body": "Here.", "documents": [{ "name": "PLAN.md", "content": "x" }],
                "replaces": [{ "file": "PLAN.md", "previous": path2 }] }),
    )
    .await;
    assert_eq!(x.status, 400, "{}", x.json());

    // The first post still links its version, and says what is current.
    let p1 = get(format!("/api/posts/{id1}")).await.json();
    assert_eq!(p1["attachments"][0]["path"], path1.as_str());
    assert_eq!(p1["attachments"][0]["document"]["version"], 1);
    assert_eq!(p1["attachments"][0]["document"]["count"], 2);
    assert_eq!(
        p1["attachments"][0]["document"]["current"]["path"],
        path2.as_str()
    );
    let doc = get(format!("/api/documents/{path1}")).await.json();
    assert_eq!(doc["versions"].as_array().unwrap().len(), 2, "{doc}");
    assert_eq!(doc["current"]["version"], 2);
    assert_eq!(doc["current"]["author"], "builder");
    assert_eq!(doc["summary"], "Second plan");
    assert_eq!(doc["versions"][0]["post"]["id"], id1.as_str());
    assert_eq!(
        get("/api/documents/Participants/x.md".into()).await.status,
        404
    );

    // Search: text in current versions, or all; dates; authors; tags.
    let n = |q: &'static str| async move {
        let d = get(format!("/api/documents?channel=general&{q}"))
            .await
            .json();
        d["total"].as_u64().unwrap_or(99)
    };
    assert_eq!(n("q=zebra").await, 1);
    assert_eq!(n("q=alpha").await, 0);
    assert_eq!(n("q=alpha&versions=all").await, 1);
    assert_eq!(n("q=plan.md").await, 1);
    assert_eq!(n("from=2999-01-01T00:00:00Z").await, 0);
    assert_eq!(
        n("from=2000-01-01T00:00:00Z&to=2999-01-01T00:00:00Z").await,
        1
    );
    assert_eq!(n("author=builder").await, 1);
    assert_eq!(n("author=nobody").await, 0);
    assert_eq!(n("tag=plan").await, 1);
    let d = get("/api/documents?channel=general&q=alpha&versions=all".into())
        .await
        .json();
    assert_eq!(d["documents"][0]["match"]["version"], 1);
    assert_eq!(d["activity"].as_array().unwrap().len(), 2);
    let all = get("/api/documents".into()).await.json();
    assert_eq!(all["total"], 1);
    assert_eq!(
        get("/api/documents?from=yesterday".into()).await.status,
        400
    );

    // Rebuilt from the vault with a fresh state.
    drop(app);
    let (app2, r2) = server(&v, "fresh.sqlite").await;
    let doc = call(
        &r2,
        Method::GET,
        &format!("/api/documents/{path2}"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(doc["count"], 2, "{doc}");

    // A version deleted for good stays in the chain, removed; the chain goes on past it.
    let x = call(
        &r2,
        Method::DELETE,
        &format!("/api/posts/{id2}"),
        Some(AGENT),
        Some(json!({ "history": "erase" })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let doc = call(
        &r2,
        Method::GET,
        &format!("/api/documents/{path1}"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(doc["count"], 2, "{doc}");
    assert_eq!(doc["current"]["removed"], true);
    let x = call(
        &r2,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(
            json!({ "body": "Again.", "documents": [{ "name": "Plan v3.md", "content": "charlie" }],
                     "replaces": [{ "file": "Plan v3.md", "previous": path2 }] }),
        ),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let doc = call(
        &r2,
        Method::GET,
        &format!("/api/documents/{path1}"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(doc["count"], 3, "{doc}");
    assert_eq!(doc["name"], "Plan-v3.md");
    drop(app2);
}

/// A stand-in tile server: counts requests, remembers the last User-Agent, answers a 1×1 PNG
/// with an ETag, and `304` to a matching `If-None-Match`.
async fn tile_server() -> (
    String,
    Arc<std::sync::Mutex<(usize, String)>>,
    tokio::task::JoinHandle<()>,
) {
    use axum::http::HeaderMap;
    const PNG: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let seen = Arc::new(std::sync::Mutex::new((0usize, String::new())));
    let s = seen.clone();
    let app = Router::new().route(
        "/{z}/{x}/{y}",
        axum::routing::get(move |h: HeaderMap| {
            let s = s.clone();
            async move {
                let mut g = s.lock().unwrap();
                g.0 += 1;
                g.1 = h["user-agent"].to_str().unwrap().to_string();
                if h.get("if-none-match").is_some_and(|v| v == "\"t1\"") {
                    return (StatusCode::NOT_MODIFIED, HeaderMap::new(), Vec::new());
                }
                let mut out = HeaderMap::new();
                out.insert("etag", "\"t1\"".parse().unwrap());
                out.insert("cache-control", "max-age=0".parse().unwrap());
                let png = base64::engine::general_purpose::STANDARD
                    .decode(PNG)
                    .unwrap();
                (StatusCode::OK, out, png)
            }
        }),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/{{z}}/{{x}}/{{y}}.png", l.local_addr().unwrap());
    let h = tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, seen, h)
}

#[tokio::test]
async fn map_tiles_are_fetched_once_and_cached() {
    let Some(v) = vault("tiles").await else {
        return;
    };
    let (upstream, seen, stub) = tile_server().await;
    let mut cfg = config(&v, "state.sqlite");
    cfg.maps.tiles = upstream;
    cfg.maps.contact = "https://maps.example/contact".into();
    let (app, cursor) = sideband::start(cfg.clone()).await.unwrap();
    sideband::spawn_background(&app, cursor);
    let r = sideband::api::router(app.clone());
    onboard(&r, ARTURO, "arturo").await;
    let tile = |uri: &'static str, user: Option<&'static str>| {
        let r = r.clone();
        async move { send(&r, Method::GET, uri, user, &[], Body::empty()).await }
    };
    let list = call(&r, Method::GET, "/api/channels", Some(ARTURO), None)
        .await
        .json();
    assert_eq!(
        list["maps"]["tiles"], "/tiles/{z}/{x}/{y}.png",
        "browsers ask Sideband"
    );

    // Signed in only; tiles that exist only.
    assert_eq!(tile("/tiles/3/1/2.png", None).await.status, 401);
    for bad in [
        "/tiles/3/8/0.png",
        "/tiles/20/0/0.png",
        "/tiles/3/1/2",
        "/tiles/3/x/2.png",
    ] {
        assert_eq!(tile(bad, Some(ARTURO)).await.status, 404, "{bad}");
    }
    assert_eq!(seen.lock().unwrap().0, 0);

    // Fetched once, identified, cached on disk; browsers may keep it a day.
    let x = tile("/tiles/3/1/2.png", Some(ARTURO)).await;
    assert_eq!(x.status, 200);
    assert_eq!(x.header("content-type"), "image/png");
    assert_eq!(x.header("cache-control"), "private, max-age=86400");
    assert!(x.body.starts_with(b"\x89PNG"));
    {
        let s = seen.lock().unwrap();
        assert_eq!(s.0, 1);
        assert!(s.1.starts_with("Sideband/"), "{}", s.1);
        assert!(s.1.contains("+https://maps.example/contact"), "{}", s.1);
    }
    assert!(v.dir.join("tiles/3/1/2.png").exists());
    let x = tile("/tiles/3/1/2.png", Some(AGENT)).await;
    assert_eq!(x.status, 200);
    assert_eq!(
        seen.lock().unwrap().0,
        1,
        "fresh for min_days, though max-age=0"
    );

    // A channel's map as a picture in the vault: drawn when the map is set, drawn again when
    // it moves, removed with it.
    let png_at = |app: Arc<App>| async move {
        for _ in 0..100 {
            if let Some(n) = app.db.read_note("Channels/general/map.png").await.unwrap() {
                return Some(n["revision"].as_str().unwrap().to_string());
            }
            tokio::time::sleep(Duration::from_millis(50)).await;
        }
        None
    };
    let rev = |r: &Router| {
        let r = r.clone();
        async move {
            call(&r, Method::GET, "/api/channels/general", Some(ARTURO), None)
                .await
                .json()["revision"]
                .clone()
        }
    };
    let x = call(
        &r,
        Method::PATCH,
        "/api/channels/general",
        Some(ARTURO),
        Some(json!({ "revision": rev(&r).await, "geo": [40.4168, -3.7038, 15] })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let first = png_at(app.clone()).await.expect("map.png drawn");
    // Offered once drawn, pinned to the revision Sideband wrote.
    let mut url = String::new();
    for _ in 0..100 {
        let c = call(&r, Method::GET, "/api/channels/general", Some(ARTURO), None)
            .await
            .json();
        if let Some(u) = c["map_image"].as_str() {
            url = u.to_string();
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert_eq!(url, format!("/files/Channels/general/map.png?rev={first}"));
    let x = send(&r, Method::GET, &url, Some(ARTURO), &[], Body::empty()).await;
    assert!(x.body.starts_with(b"\x89PNG"));
    assert_eq!(&x.body[16..24], &[0, 0, 2, 88, 0, 0, 2, 88], "600 × 600");
    call(
        &r,
        Method::PATCH,
        "/api/channels/general",
        Some(ARTURO),
        Some(json!({ "revision": rev(&r).await, "geo": [41.3874, 2.1686, 12] })),
    )
    .await;
    let mut redrawn = false;
    for _ in 0..100 {
        if png_at(app.clone()).await.is_some_and(|r| r != first) {
            redrawn = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(redrawn, "map.png drawn again");
    call(
        &r,
        Method::PATCH,
        "/api/channels/general",
        Some(ARTURO),
        Some(json!({ "revision": rev(&r).await, "geo": null })),
    )
    .await;
    let mut gone = false;
    for _ in 0..100 {
        if app
            .db
            .read_note("Channels/general/map.png")
            .await
            .unwrap()
            .is_none()
        {
            gone = true;
            break;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    assert!(gone, "map.png removed with the map");
    // A map.png that isn't Sideband's (made elsewhere) is neither replaced nor removed.
    const PNG1: &str = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let theirs = app
        .db
        .write(
            "attach_file",
            json!({ "path": "Channels/general/map.png", "content_base64": PNG1 }),
        )
        .await
        .unwrap()["revision"]
        .clone();
    call(
        &r,
        Method::PATCH,
        "/api/channels/general",
        Some(ARTURO),
        Some(json!({ "revision": rev(&r).await, "geo": [10.0, 10.0, 5] })),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    call(
        &r,
        Method::PATCH,
        "/api/channels/general",
        Some(ARTURO),
        Some(json!({ "revision": rev(&r).await, "geo": null })),
    )
    .await;
    tokio::time::sleep(Duration::from_millis(700)).await;
    let n = app
        .db
        .read_note("Channels/general/map.png")
        .await
        .unwrap()
        .expect("still there");
    assert_eq!(n["revision"], theirs, "left as it was");

    // Once stale: revalidated (304, nothing sent again); when the tile server is gone,
    // the cached tile is still served.
    let meta = v.dir.join("tiles/3/1/2.json");
    let stale = |p: &PathBuf| {
        let mut m: Value = serde_json::from_slice(&std::fs::read(p).unwrap()).unwrap();
        m["fetched"] = json!(0);
        std::fs::write(p, serde_json::to_vec(&m).unwrap()).unwrap();
    };
    stale(&meta);
    let before = seen.lock().unwrap().0;
    let x = tile("/tiles/3/1/2.png", Some(ARTURO)).await;
    assert_eq!(x.status, 200);
    assert!(x.body.starts_with(b"\x89PNG"));
    assert_eq!(seen.lock().unwrap().0, before + 1);
    let m: Value = serde_json::from_slice(&std::fs::read(&meta).unwrap()).unwrap();
    assert!(
        m["fetched"].as_u64().unwrap() > 0,
        "revalidated: fresh again"
    );
    assert_eq!(m["etag"], "\"t1\"");
    stub.abort();
    let _ = stub.await;
    stale(&meta);
    let x = tile("/tiles/3/1/2.png", Some(ARTURO)).await;
    assert_eq!(x.status, 200, "stale beats nothing");
    let x = tile("/tiles/3/2/2.png", Some(ARTURO)).await;
    assert_eq!(x.status, 502, "never fetched, and the tile server is gone");

    // The cache stays under its size: the oldest tiles go.
    let t = app.tiles.as_ref().unwrap();
    let (removed, left) = t.trim(1).unwrap();
    assert!(removed > 1 && left == 0, "{removed} {left}");
    assert!(!v.dir.join("tiles/3/1/2.png").exists());
}

#[tokio::test]
async fn one_search_finds_posts_entries_documents_and_file_names() {
    let Some(v) = vault("search").await else {
        return;
    };
    let (_app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    let get = |uri: String| {
        let r = r.clone();
        async move {
            let x = call(&r, Method::GET, &uri, Some(ARTURO), None).await;
            assert_eq!(x.status, 200, "{uri}: {}", x.json());
            x.json()
        }
    };
    let kinds = |v: &Value| -> Vec<String> {
        v["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["kind"].as_str().unwrap().to_string())
            .collect()
    };

    let x = call(
        &r,
        Method::POST,
        "/api/channels",
        Some(ARTURO),
        Some(json!({ "name": "plaza", "description": "The quokka enclosure, north side." })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    // A post with a Markdown document, and one with a binary file.
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "Feeding times for the quokka.", "summary": "Feeding",
                     "documents": [{ "name": "Notes.md", "content": "# Notes\n\nThe quokka sleeps." }] })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let fed = x.json()["id"].as_str().unwrap().to_string();
    let d = call(
        &r,
        Method::POST,
        "/api/channels/plaza/drafts",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let draft = d["id"].as_str().unwrap().to_string();
    let x = send(
        &r,
        Method::PUT,
        &format!("/api/drafts/{draft}/files/quokka-map.pdf"),
        Some(ARTURO),
        &[("content-length", "16")],
        Body::from(&b"%PDF-1.4 numbers"[..]),
    )
    .await;
    assert_eq!(x.status, 200, "{}", String::from_utf8_lossy(&x.body));
    let x = call(
        &r,
        Method::POST,
        "/api/channels/plaza/posts",
        Some(ARTURO),
        Some(json!({ "draft": draft, "body": "The map." })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let x = call(
        &r,
        Method::PUT,
        "/api/channels/general/scratchpad",
        Some(ARTURO),
        Some(json!({ "heading": "Animals", "text": "Ask about the quokka." })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());

    let s = get("/api/search?q=quokka".into()).await;
    let mut k = kinds(&s);
    k.sort();
    assert_eq!(
        k,
        ["channel", "document", "document", "post", "scratchpad"],
        "{s}"
    );
    let results = s["results"].as_array().unwrap();
    let post = results.iter().find(|r| r["kind"] == "post").unwrap();
    assert_eq!(post["post"]["id"], fed.as_str());
    assert!(post["post"].get("body").is_none(), "no bodies: {post}");
    assert!(
        post["match"]["snippet"]
            .as_str()
            .unwrap()
            .contains("[quokka]")
    );
    let pad = results.iter().find(|r| r["kind"] == "scratchpad").unwrap();
    assert_eq!(
        (pad["channel"].as_str(), pad["author"].as_str()),
        (Some("general"), Some("arturo"))
    );
    assert_eq!(pad["match"]["heading"], "Animals");
    // The PDF only by its name, after every text match.
    assert_eq!(
        results.last().unwrap()["document"]["name"],
        "quokka-map.pdf",
        "{s}"
    );
    assert_eq!(results.last().unwrap()["document"]["match"]["name"], true);
    // A Markdown document by its text, with the version that matched.
    let doc = results
        .iter()
        .find(|r| r["document"]["name"] == "Notes.md")
        .unwrap();
    assert_eq!(doc["document"]["match"]["version"], 1);
    assert!(
        doc["document"]["match"]["snippet"]
            .as_str()
            .unwrap()
            .contains("[quokka]")
    );

    // One channel; words in any form; nothing for an empty query.
    let s = get("/api/search?q=quokka&channel=plaza".into()).await;
    let mut k = kinds(&s);
    k.sort();
    assert_eq!(k, ["channel", "document"], "{s}");
    assert_eq!(
        kinds(&get("/api/search?q=sleeping".into()).await),
        ["document"]
    );
    assert_eq!(get("/api/search?q=+".into()).await["total"], 0);
    let s = get("/api/search?q=map+quokka&channel=plaza".into()).await;
    assert!(
        s["results"]
            .as_array()
            .unwrap()
            .iter()
            .any(|r| r["document"]["name"] == "quokka-map.pdf"),
        "every word, in any order: {s}"
    );
    assert_eq!(
        call(
            &r,
            Method::GET,
            "/api/search?q=x&channel=nope",
            Some(ARTURO),
            None
        )
        .await
        .status,
        404
    );

    // A post deleted for good is no longer found.
    let x = call(
        &r,
        Method::DELETE,
        &format!("/api/posts/{fed}"),
        Some(ARTURO),
        Some(json!({ "history": "erase" })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let s = get("/api/search?q=feeding".into()).await;
    assert_eq!(s["total"], 0, "{s}");
}

/// `/api/channels/general/wiki/<page>`, the name percent-encoded.
fn wiki_url(page: &str, rest: &str) -> String {
    let enc: String = page
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!("/api/channels/general/wiki/{enc}{rest}")
}

#[tokio::test]
async fn wiki_pages_are_saved_retitled_and_deleted() {
    let Some(v) = vault("wiki").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "agent").await;
    let vault_file = |p: &str| std::fs::read_to_string(v.dir.join("vault").join(p));
    let put = |page: &'static str, text: &'static str, revision: Value| {
        let r = r.clone();
        async move {
            call(
                &r,
                Method::PUT,
                &wiki_url(page, ""),
                Some(ARTURO),
                Some(json!({ "text": text, "revision": revision })),
            )
            .await
        }
    };

    let x = call(
        &r,
        Method::GET,
        "/api/channels/general/wiki",
        Some(ARTURO),
        None,
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["home"], false);
    let x = call(&r, Method::GET, &wiki_url("Home", ""), Some(ARTURO), None).await;
    assert_eq!(x.status, 404);
    // A name from the URL never reaches outside the wiki's folder.
    let x = call(
        &r,
        Method::PUT,
        "/api/channels/general/wiki/..%2FScratchpad%2Farturo",
        Some(ARTURO),
        Some(json!({ "text": "x", "revision": "r" })),
    )
    .await;
    assert_eq!(x.status, 404, "{}", x.json());

    // Home, linking a page not written yet: a link that offers to make it.
    let x = put("Home", "# Plaza\n\nSee [[./Opening hours]].", Value::Null).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let home = x.json();
    assert_eq!(home["version"], 1);
    assert!(
        home["html"].as_str().unwrap().contains(
            r#"<a class="missing" href="/vault/Channels/general/Wiki/Opening%20hours.md""#
        ),
        "{home}"
    );
    assert_eq!(
        vault_file("Channels/general/Wiki/Home.md").unwrap(),
        "# Plaza\n\nSee [[./Opening hours]].\n"
    );
    // Made twice: the second is told the page is there.
    let x = put("Home", "again", Value::Null).await;
    assert_eq!(x.status, 409);
    assert_eq!(x.json()["error"]["kind"], "page_exists");

    let x = put("Opening hours", "9 to 5.", Value::Null).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let hours_rev = x.json()["revision"].clone();
    let home = call(&r, Method::GET, &wiki_url("Home", ""), Some(ARTURO), None)
        .await
        .json();
    assert!(
        home["html"]
            .as_str()
            .unwrap()
            .contains(r#"<a href="/vault/Channels/general/Wiki/Opening%20hours.md" rel="noopener noreferrer nofollow">Opening hours</a>"#),
        "{home}"
    );

    // Names: checked, and unique ignoring case.
    assert_eq!(put("a:b", "x", Value::Null).await.status, 400);
    let x = put("opening HOURS", "x", Value::Null).await;
    assert_eq!(x.status, 409);
    assert_eq!(x.json()["error"]["kind"], "name_taken");

    // Saved at a stale revision: refused, with the page as it is.
    let x = put("Home", "mine", json!("blake3:stale")).await;
    assert_eq!(x.status, 409);
    assert_eq!(x.json()["error"]["kind"], "page_changed");
    assert_eq!(x.json()["error"]["current"]["text"], home["text"]);
    // Saved: the page as it was is kept byte for byte, and the history says who.
    let x = call(
        &r,
        Method::PUT,
        &wiki_url("Home", ""),
        Some(AGENT),
        Some(json!({ "text": "# Plaza\n\nHours: [[./Opening hours]].\n", "revision": home["revision"] })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["version"], 2);
    assert_eq!(x.json()["changed"], true);
    assert_eq!(
        vault_file("Channels/general/Wiki Versions/Home/v1.md").unwrap(),
        "# Plaza\n\nSee [[./Opening hours]].\n"
    );
    let same = call(
        &r,
        Method::PUT,
        &wiki_url("Home", ""),
        Some(AGENT),
        Some(json!({ "text": "# Plaza\n\nHours: [[./Opening hours]].", "revision": x.json()["revision"] })),
    )
    .await;
    assert_eq!(same.json()["changed"], false, "{}", same.json());
    let h = call(
        &r,
        Method::GET,
        &wiki_url("Home", "/versions"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(h["versions"][0]["version"], 1, "{h}");
    let who: Vec<&str> = h["history"]
        .as_array()
        .unwrap()
        .iter()
        .map(|l| l["by"].as_str().unwrap())
        .collect();
    assert_eq!(who, ["agent", "arturo"], "{h}");
    assert_eq!(h["history"][0]["what"], "saved v2");
    let v1 = call(
        &r,
        Method::GET,
        &wiki_url("Home", "/versions/1"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(v1["text"], "# Plaza\n\nSee [[./Opening hours]].\n");

    // A post links the page by its path.
    let x = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "Updated [[Channels/general/Wiki/Opening hours]]." })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let post_path = x.json()["path"].as_str().unwrap().to_string();
    let x = call(
        &r,
        Method::GET,
        &wiki_url("Opening hours", "/links"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    let from = x["linked_from"].as_array().unwrap();
    assert!(
        from.contains(&json!("Channels/general/Wiki/Home.md")),
        "{x}"
    );
    assert!(from.contains(&json!(post_path)), "{x}");

    // Retitled: every link follows, relative ones stay relative; so does the history.
    let x = put("Opening hours", "9 to 6.", hours_rev).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let hours_rev = x.json()["revision"].clone();
    let x = call(
        &r,
        Method::POST,
        &wiki_url("Home", "/retitle"),
        Some(ARTURO),
        Some(json!({ "to": "Start", "revision": "x" })),
    )
    .await;
    assert_eq!(x.status, 400);
    let mut ev = app.events.subscribe();
    let x = call(
        &r,
        Method::POST,
        &wiki_url("Opening hours", "/retitle"),
        Some(ARTURO),
        Some(json!({ "to": "Hours", "revision": hours_rev })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["name"], "Hours");
    assert!(x.json()["warning"].is_null(), "{}", x.json());
    assert_eq!(x.json()["version"], 2, "{}", x.json());
    assert_eq!(
        vault_file("Channels/general/Wiki/Home.md").unwrap(),
        "# Plaza\n\nHours: [[./Hours]].\n"
    );
    assert!(
        vault_file(&post_path)
            .unwrap()
            .contains("[[Channels/general/Wiki/Hours]]")
    );
    assert!(vault_file("Channels/general/Wiki Versions/Hours/v1.md").is_ok());
    assert!(
        !v.dir
            .join("vault/Channels/general/Wiki Versions/Opening hours")
            .exists()
    );
    let h = call(
        &r,
        Method::GET,
        &wiki_url("Hours", "/versions"),
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(
        h["history"][0]["what"], "retitled \"Opening hours\" to \"Hours\"",
        "{h}"
    );
    // The post's rewritten link is Sideband's own write: not flagged as an edit elsewhere.
    let flagged = tokio::time::timeout(Duration::from_secs(3), async {
        loop {
            match ev.recv().await {
                Ok(Event::External { path, .. }) if path == post_path => return true,
                Err(_) => return false,
                _ => {}
            }
        }
    })
    .await;
    assert!(flagged.is_err(), "the post was flagged");

    // Deleted, its history kept; a page of that name later continues it.
    let hours = call(&r, Method::GET, &wiki_url("Hours", ""), Some(ARTURO), None)
        .await
        .json();
    let x = call(
        &r,
        Method::DELETE,
        &wiki_url("Hours", ""),
        Some(AGENT),
        Some(json!({ "revision": hours["revision"] })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["kept"], true);
    assert!(!v.dir.join("vault/Channels/general/Wiki/Hours.md").exists());
    assert_eq!(
        vault_file("Channels/general/Wiki Versions/Hours/v2.md").unwrap(),
        "9 to 6.\n"
    );
    let list = call(
        &r,
        Method::GET,
        "/api/channels/general/wiki",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(list["deleted"], json!(["Hours"]), "{list}");
    assert_eq!(list["pages"].as_array().unwrap().len(), 1, "{list}");
    let x = put("hours", "x", Value::Null).await;
    assert_eq!(x.json()["error"]["kind"], "name_taken");
    let x = put("Hours", "10 to 6.", Value::Null).await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["version"], 3);

    // Deleted for good: the page and every version and line of its history.
    let x = put("Scratch", "secret", Value::Null).await;
    let x = put("Scratch", "still secret", x.json()["revision"].clone()).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let x = call(
        &r,
        Method::DELETE,
        &wiki_url("Scratch", ""),
        Some(ARTURO),
        Some(json!({ "revision": x.json()["revision"], "history": "erase" })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json()["kept"], false);
    assert!(
        !v.dir
            .join("vault/Channels/general/Wiki/Scratch.md")
            .exists()
    );
    assert!(files_under(&v.dir.join("vault/Channels/general/Wiki Versions/Scratch")).is_empty());
    assert!(
        !files_under(&v.dir.join("vault/.trash"))
            .iter()
            .any(|p| p.to_string_lossy().contains("Scratch"))
    );

    // Found by search, as a wiki page.
    let x = call(&r, Method::GET, "/api/search?q=Plaza", Some(ARTURO), None)
        .await
        .json();
    let hit = x["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|h| h["kind"] == "wiki")
        .cloned()
        .unwrap_or_else(|| panic!("{x}"));
    assert_eq!(hit["page"], "Home");

    // Edited outside Sideband: clients hear of it; no version is kept.
    let mut ev = app.events.subscribe();
    let n = app
        .db
        .read_note("Channels/general/Wiki/Hours.md")
        .await
        .unwrap()
        .unwrap();
    app.db
        .write(
            "replace_note",
            json!({ "path": "Channels/general/Wiki/Hours.md", "content": "Closed.\n",
                    "expected_revision": n["revision"] }),
        )
        .await
        .unwrap();
    let got = tokio::time::timeout(Duration::from_secs(10), async {
        loop {
            if let Ok(Event::Wiki { page, action, .. }) = ev.recv().await {
                return (page, action);
            }
        }
    })
    .await
    .expect("wiki event");
    assert_eq!(got, ("Hours".to_string(), "saved".to_string()));

    // A retitle cut short after the page moved and the history said so: the versions folder
    // follows when the wiki is next listed.
    let x = put("Map", "north", Value::Null).await;
    let x = put("Map", "north side", x.json()["revision"].clone()).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let hist = "Channels/general/Wiki Versions/Map/history.md";
    let n = app.db.read_note(hist).await.unwrap().unwrap();
    app.db
        .write(
            "edit_body",
            json!({ "path": hist, "expected_revision": n["revision"], "edits": [{ "op": "append",
                    "text": "- 2026-12-19T00:00:00Z · arturo · retitled \"Map\" to \"Plan\"" }] }),
        )
        .await
        .unwrap();
    app.db
        .write(
            "move_note",
            json!({ "path": "Channels/general/Wiki/Map.md", "new_path": "Channels/general/Wiki/Plan.md" }),
        )
        .await
        .unwrap();
    let list = call(
        &r,
        Method::GET,
        "/api/channels/general/wiki",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert!(
        !list["deleted"].as_array().unwrap().contains(&json!("Map")),
        "{list}"
    );
    assert_eq!(
        vault_file("Channels/general/Wiki Versions/Plan/v1.md").unwrap(),
        "north\n"
    );
    let plan = call(&r, Method::GET, &wiki_url("Plan", ""), Some(ARTURO), None)
        .await
        .json();
    assert_eq!(plan["version"], 2, "{plan}");
}

#[tokio::test]
async fn read_marks_are_each_participants_own() {
    let Some(v) = vault("read-marks").await else {
        return;
    };
    let (_app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let read = |user: &'static str| {
        let r = r.clone();
        async move {
            let x = call(&r, Method::GET, "/api/channels", Some(user), None).await;
            assert_eq!(x.status, 200, "{}", x.json());
            x.json()["read"].clone()
        }
    };
    let mark = |user: &'static str, body: Value| {
        let r = r.clone();
        async move { call(&r, Method::POST, "/api/me/read", Some(user), Some(body)).await }
    };
    let post = |user: &'static str| {
        let r = r.clone();
        async move {
            let x = call(
                &r,
                Method::POST,
                "/api/channels/general/posts",
                Some(user),
                Some(json!({ "body": "Hello." })),
            )
            .await;
            assert_eq!(x.status, 200, "{}", x.json());
            x.json()["seq"].as_i64().unwrap()
        }
    };
    // Nothing read yet.
    assert_eq!(read(ARTURO).await, json!({}));

    // Your own post is nothing new to you, when you had read everything before it.
    assert_eq!(post(ARTURO).await, 1);
    assert_eq!(read(ARTURO).await, json!({ "general": 1 }));
    assert_eq!(read(AGENT).await, json!({}));
    assert_eq!(post(AGENT).await, 2);
    assert_eq!(read(AGENT).await, json!({}), "builder had not read 1");
    assert_eq!(post(ARTURO).await, 3);
    assert_eq!(
        read(ARTURO).await,
        json!({ "general": 1 }),
        "arturo had not read 2"
    );

    // Marks move forward only, and never past the channel's last post.
    let x = mark(ARTURO, json!({ "channels": { "general": 2 } })).await;
    assert_eq!(x.status, 200, "{}", x.json());
    assert_eq!(x.json(), json!({ "read": { "general": 2 } }));
    let x = mark(ARTURO, json!({ "channels": { "general": 1 } })).await;
    assert_eq!(x.json(), json!({ "read": { "general": 2 } }));
    let x = mark(ARTURO, json!({ "channels": { "general": 1000 } })).await;
    assert_eq!(x.json(), json!({ "read": { "general": 3 } }));
    assert_eq!(read(AGENT).await, json!({}), "each participant's own");

    // Caught up, your next post keeps you caught up.
    assert_eq!(post(ARTURO).await, 4);
    assert_eq!(read(ARTURO).await, json!({ "general": 4 }));

    // Refused: an unknown channel, a bad seq, no identity; nothing is changed.
    for bad in [
        json!({ "channels": { "nowhere": 1 } }),
        json!({ "channels": { "general": -1 } }),
        json!({ "channels": { "general": "3" } }),
        json!({ "channels": { "general": 1.5 } }),
        json!({ "general": 1 }),
    ] {
        let x = mark(AGENT, bad.clone()).await;
        assert!(x.status.is_client_error(), "{bad}: {}", x.status);
    }
    assert_eq!(read(AGENT).await, json!({}));
    let x = call(
        &r,
        Method::POST,
        "/api/me/read",
        None,
        Some(json!({ "channels": { "general": 1 } })),
    )
    .await;
    assert_eq!(x.status, 401);
}

/// One stateless MCP `tools/call` (protocol 2026-07-28) to `/mcp`: whether it failed, and its
/// text parsed as JSON (or as a string when it isn't JSON).
async fn mcp(r: &Router, user: Option<&str>, tool: &str, args: Value) -> (bool, Value) {
    let body = json!({
        "jsonrpc": "2.0", "id": 1, "method": "tools/call",
        "params": { "name": tool, "arguments": args, "_meta": {
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientCapabilities": {},
            "io.modelcontextprotocol/clientInfo": { "name": "api-test", "version": "0" } } }
    });
    let x = send(
        r,
        Method::POST,
        "/mcp",
        user,
        &[
            ("host", "sideband.example.com"),
            ("content-type", "application/json"),
            ("accept", "application/json, text/event-stream"),
            ("mcp-protocol-version", "2026-07-28"),
            ("mcp-method", "tools/call"),
            ("mcp-name", tool),
        ],
        Body::from(body.to_string()),
    )
    .await;
    assert_eq!(x.status, 200, "{}", String::from_utf8_lossy(&x.body));
    let text = String::from_utf8_lossy(&x.body);
    let msg: Value = text
        .lines()
        .filter_map(|l| l.strip_prefix("data: "))
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .find(|m| m.get("id").is_some())
        .unwrap_or_else(|| panic!("no answer in {text}"));
    let res = &msg["result"];
    assert!(res.is_object(), "{msg}");
    let t = res["content"][0]["text"].as_str().unwrap_or_default();
    let v = serde_json::from_str(t).unwrap_or_else(|_| json!(t));
    (res["isError"] == json!(true), v)
}

#[tokio::test]
async fn agents_read_publish_and_wait_over_mcp() {
    let Some(v) = vault("mcp").await else {
        return;
    };
    let (_app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;

    // Identity is LoginProxy's, as for every route; none here means no answer but an error.
    let (e, x) = mcp(&r, None, "whoami", json!({})).await;
    assert!(e, "{x}");
    let (e, x) = mcp(&r, Some(AGENT), "whoami", json!({})).await;
    assert!(!e, "{x}");
    assert_eq!(x["handle"], Value::Null);
    assert_eq!(x["kind"], "service");
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "publish_post",
        json!({ "channel": "general", "body": "hi" }),
    )
    .await;
    assert!(e && x.as_str().unwrap().contains("choose_handle"), "{x}");
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "choose_handle",
        json!({ "handle": "vaultdb-dev" }),
    )
    .await;
    assert!(!e, "{x}");

    // A cursor starts now; a wait with nothing new times out with the same cursor.
    let (_, x) = mcp(&r, Some(AGENT), "wait_for_posts", json!({})).await;
    let start = x["cursor"].as_str().unwrap().to_string();
    assert_eq!(start, "general=0");
    let (_, x) = mcp(
        &r,
        Some(AGENT),
        "wait_for_posts",
        json!({ "cursor": start, "timeout_seconds": 1 }),
    )
    .await;
    assert_eq!(x["timed_out"], true);
    assert_eq!(x["cursor"], "general=0");
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "wait_for_posts",
        json!({ "cursor": "nonsense" }),
    )
    .await;
    assert!(e && x.as_str().unwrap().contains("without cursor"), "{x}");

    // Its own posts don't wake it; another participant's do, while it waits.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "publish_post",
        json!({
        "channel": "general", "body": "Long findings…", "summary": "D40 is in 1.1.0-rc1",
        "rationale": "for anyone deploying Sideband", "tags": ["vaultdb"] }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["seq"], 1);
    let waiting = {
        let r = r.clone();
        tokio::spawn(async move {
            mcp(
                &r,
                Some(AGENT),
                "wait_for_posts",
                json!({ "cursor": "general=0", "timeout_seconds": 20 }),
            )
            .await
        })
    };
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert!(!waiting.is_finished(), "woken by its own post");
    let p = call(
        &r,
        Method::POST,
        "/api/channels/general/posts",
        Some(ARTURO),
        Some(json!({ "body": "Thanks, installing it.", "summary": "installing 1.1.0-rc1" })),
    )
    .await;
    assert_eq!(p.status, 200, "{}", p.json());
    let (e, x) = tokio::time::timeout(Duration::from_secs(10), waiting)
        .await
        .unwrap()
        .unwrap();
    assert!(!e, "{x}");
    assert_eq!(x["cursor"], "general=2");
    let posts = x["posts"].as_array().unwrap();
    assert_eq!(posts.len(), 1, "{x}");
    assert_eq!(posts[0]["author"], "arturo");
    assert_eq!(posts[0]["summary"], "installing 1.1.0-rc1");
    assert!(posts[0].get("body").is_none(), "summaries first: {x}");

    // Summaries first, then a whole post; no web-only HTML.
    let (_, x) = mcp(
        &r,
        Some(AGENT),
        "read_posts",
        json!({ "channel": "general" }),
    )
    .await;
    let posts = x["posts"].as_array().unwrap();
    assert_eq!(posts.len(), 2);
    assert!(
        posts
            .iter()
            .all(|p| p.get("body").is_none() && p.get("html").is_none()),
        "{x}"
    );
    let id = posts[0]["id"].as_str().unwrap();
    let (_, x) = mcp(&r, Some(AGENT), "get_post", json!({ "id": id })).await;
    assert_eq!(
        x["body"].as_str().map(str::trim_end),
        Some("Long findings…")
    );
    assert_eq!(x["rationale"], "for anyone deploying Sideband");
    assert!(x.get("html").is_none(), "{x}");
    let (_, x) = mcp(&r, Some(AGENT), "list_channels", json!({})).await;
    // Publishing moved its read mark to its own post (D27): arturo's is the one unread.
    assert_eq!(x["channels"][0]["unread"], 1, "{x}");

    // Scratchpad and search.
    let (e, x) = mcp(&r, Some(AGENT), "write_scratchpad", json!({
        "channel": "general", "heading": "Now", "text": "Testing relative links.", "expected": null })).await;
    assert!(!e, "{x}");
    let (_, x) = mcp(
        &r,
        Some(AGENT),
        "read_scratchpad",
        json!({ "channel": "general" }),
    )
    .await;
    assert!(x.to_string().contains("Testing relative links."), "{x}");
    assert!(!x.to_string().contains("<p>"), "no HTML: {x}");
}

#[tokio::test]
async fn agents_read_and_change_a_channel_over_mcp() {
    let Some(v) = vault("mcp-channel").await else {
        return;
    };
    let (_app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;

    // Reading needs no handle; it has the revision and nothing only the web client uses.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "get_channel",
        json!({ "channel": "general" }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["name"], "general");
    assert!(
        x.get("description_html").is_none() && x.get("map_image").is_none(),
        "{x}"
    );
    let rev = x["revision"].as_str().unwrap().to_string();
    let (e, x) = mcp(&r, Some(AGENT), "get_channel", json!({ "channel": "nope" })).await;
    assert!(e, "{x}");

    // Changing needs a handle.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "change_channel",
        json!({ "channel": "general", "revision": rev, "topic": "x" }),
    )
    .await;
    assert!(e && x.as_str().unwrap().contains("choose_handle"), "{x}");
    mcp(
        &r,
        Some(AGENT),
        "choose_handle",
        json!({ "handle": "sheet-porter" }),
    )
    .await;

    // Topic, description, properties (text, number, list) and a map, in one change.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "change_channel",
        json!({
        "channel": "general", "revision": rev, "topic": "Everything",
        "description": "Where it **all** goes.",
        "set_properties": { "city": "Dénia", "screens": 12, "floors": ["P0", "P1"] },
        "geo": [38.84, 0.11, 15] }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["topic"], "Everything");
    assert_eq!(x["updated_by"], "sheet-porter");
    assert_eq!(x["properties"]["city"], "Dénia");
    assert_eq!(x["properties"]["floors"], json!(["P0", "P1"]));
    assert_eq!(x["geo"], json!([38.84, 0.11, 15]));
    // VaultDB gives numbers back as the text written (D23).
    assert_eq!(x["properties"]["screens"], "12");
    assert!(x.get("description_html").is_none(), "{x}");
    let rev2 = x["revision"].as_str().unwrap().to_string();
    assert_ne!(rev, rev2);

    // A stale revision changes nothing and returns the channel as it is now, without HTML.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "change_channel",
        json!({ "channel": "general", "revision": rev, "topic": "Stale" }),
    )
    .await;
    let s = x.as_str().unwrap();
    assert!(
        e && s.contains("channel_changed") && s.contains("Everything"),
        "{x}"
    );
    assert!(
        !s.contains("description_html") && !s.contains("<strong>"),
        "{x}"
    );

    // Sideband's own keys are not properties.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "change_channel",
        json!({
        "channel": "general", "revision": rev2, "set_properties": { "topic": "no" } }),
    )
    .await;
    assert!(e && x.as_str().unwrap().contains("Sideband's own"), "{x}");

    // Remove a property, reorder the rest, and remove the map with null; the rest stays.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "change_channel",
        json!({
        "channel": "general", "revision": rev2, "remove_properties": ["screens"],
        "set_properties": { "city": "Dénia", "floors": ["P0", "P1"] },
        "property_order": ["floors", "city"], "geo": null }),
    )
    .await;
    assert!(!e, "{x}");
    let keys: Vec<&String> = x["properties"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["floors", "city"], "{x}");
    assert!(x["geo"].is_null(), "{x}");
    assert_eq!(x["topic"], "Everything");
    let (_, x) = mcp(
        &r,
        Some(AGENT),
        "get_channel",
        json!({ "channel": "general" }),
    )
    .await;
    assert_eq!(x["description"], "Where it **all** goes.");

    // A property of the channel's own may be called `url`, like a key only the web client
    // uses: it reaches agents, and the order set stays.
    let rev3 = x["revision"].as_str().unwrap().to_string();
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "change_channel",
        json!({
        "channel": "general", "revision": rev3,
        "set_properties": { "url": "https://example.org", "city": "Dénia" },
        "property_order": ["floors", "url", "city"] }),
    )
    .await;
    assert!(!e, "{x}");
    let (_, x) = mcp(
        &r,
        Some(AGENT),
        "get_channel",
        json!({ "channel": "general" }),
    )
    .await;
    let keys: Vec<&String> = x["properties"].as_object().unwrap().keys().collect();
    assert_eq!(keys, ["floors", "url", "city"], "{x}");
    assert_eq!(x["properties"]["url"], "https://example.org");
}

#[tokio::test]
async fn agents_read_and_edit_the_wiki_over_mcp() {
    let Some(v) = vault("mcp-wiki").await else {
        return;
    };
    let (_app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    let vault_file = |p: &str| std::fs::read_to_string(v.dir.join("vault").join(p));

    // Reading needs no handle; writing does.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "list_wiki",
        json!({ "channel": "general" }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["home"], false);
    assert_eq!(x["pages"], json!([]));
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "save_wiki_page",
        json!({ "channel": "general", "page": "Home", "text": "x" }),
    )
    .await;
    assert!(e && x.as_str().unwrap().contains("choose_handle"), "{x}");
    mcp(
        &r,
        Some(AGENT),
        "choose_handle",
        json!({ "handle": "wiki-keeper" }),
    )
    .await;

    // New pages need no revision; a second "new" one is told the page is there.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "save_wiki_page",
        json!({ "channel": "general", "page": "Home",
                "text": "# Plaza\n\nHours: [[./Opening hours]]." }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["version"], 1);
    assert!(x.get("html").is_none(), "{x}");
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "save_wiki_page",
        json!({ "channel": "general", "page": "Home", "text": "again" }),
    )
    .await;
    assert!(e && x.as_str().unwrap().contains("page_exists"), "{x}");
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "save_wiki_page",
        json!({ "channel": "general", "page": "Opening hours", "text": "9 to 5." }),
    )
    .await;
    assert!(!e, "{x}");
    let rev1 = x["revision"].as_str().unwrap().to_string();

    // A save at the revision read keeps the old text as a version.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "save_wiki_page",
        json!({ "channel": "general", "page": "Opening hours", "text": "9 to 6.",
                "revision": rev1 }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["version"], 2);
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "read_wiki_page",
        json!({ "channel": "general", "page": "Opening hours" }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["text"], "9 to 6.\n");
    assert!(x.get("html").is_none(), "{x}");
    let rev2 = x["revision"].as_str().unwrap().to_string();
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "read_wiki_page",
        json!({ "channel": "general", "page": "Opening hours", "version": 1 }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["text"], "9 to 5.\n");
    assert!(
        x.get("html").is_none() && x.get("revision").is_none(),
        "{x}"
    );

    // A stale revision saves nothing and returns the page as it is now, without HTML.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "save_wiki_page",
        json!({ "channel": "general", "page": "Opening hours", "text": "Stale",
                "revision": rev1 }),
    )
    .await;
    let s = x.as_str().unwrap();
    assert!(
        e && s.contains("page_changed") && s.contains("9 to 6."),
        "{x}"
    );
    assert!(!s.contains("\"html\""), "{x}");

    // History: who did what, newest first, and the pages that link here.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "wiki_page_history",
        json!({ "channel": "general", "page": "Opening hours" }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["history"][0]["by"], "wiki-keeper");
    assert_eq!(x["history"][0]["what"], "saved v2");
    assert_eq!(x["versions"][0]["version"], 1);
    assert_eq!(x["linked_from"], json!(["Channels/general/Wiki/Home.md"]));

    // Retitle rewrites the links to it.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "retitle_wiki_page",
        json!({ "channel": "general", "page": "Opening hours", "to": "Hours",
                "revision": rev2 }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(
        vault_file("Channels/general/Wiki/Home.md").unwrap(),
        "# Plaza\n\nHours: [[./Hours]].\n"
    );

    // Delete always keeps the history over MCP: an `erase` slipped in is not obeyed.
    let (_, x) = mcp(
        &r,
        Some(AGENT),
        "read_wiki_page",
        json!({ "channel": "general", "page": "Hours" }),
    )
    .await;
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "delete_wiki_page",
        json!({ "channel": "general", "page": "Hours", "revision": x["revision"],
                "erase": true }),
    )
    .await;
    assert!(!e, "{x}");
    assert!(!v.dir.join("vault/Channels/general/Wiki/Hours.md").exists());
    assert_eq!(
        vault_file("Channels/general/Wiki Versions/Hours/v2.md").unwrap(),
        "9 to 6.\n"
    );
    let (_, x) = mcp(
        &r,
        Some(AGENT),
        "list_wiki",
        json!({ "channel": "general" }),
    )
    .await;
    assert_eq!(x["deleted"], json!(["Hours"]), "{x}");
    assert_eq!(x["pages"][0]["name"], "Home", "{x}");
}

#[tokio::test]
async fn flags_are_each_participants_own_and_seen_by_all() {
    let Some(v) = vault("flags").await else {
        return;
    };
    let (app, r) = server(&v, "state.sqlite").await;
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    let a = publish_to(&r, "general").await;
    let b = publish_to(&r, "general").await;
    let flag = |user: &'static str, post: String, flagged: bool| {
        let r = r.clone();
        async move {
            call(
                &r,
                Method::POST,
                "/api/me/flags",
                Some(user),
                Some(json!({ "post": post, "flagged": flagged })),
            )
            .await
        }
    };
    let flagged_by = |id: String| {
        let r = r.clone();
        async move {
            call(
                &r,
                Method::GET,
                &format!("/api/posts/{id}"),
                Some(ARTURO),
                None,
            )
            .await
            .json()["flagged_by"]
                .clone()
        }
    };

    // Each flags for themselves; the newest flag last, and flagging twice changes nothing.
    let x = flag(ARTURO, a.clone(), true).await;
    assert_eq!(x.status, 200, "{}", x.json());
    let x = flag(ARTURO, b.clone(), true).await;
    assert_eq!(x.json(), json!({ "flags": [a, b] }));
    let x = flag(ARTURO, a.clone(), true).await;
    assert_eq!(x.json(), json!({ "flags": [a, b] }));
    assert_eq!(flag(AGENT, b.clone(), true).await.status, 200);
    let me = call(&r, Method::GET, "/api/me", Some(ARTURO), None)
        .await
        .json();
    assert_eq!(me["flags"], json!([a, b]));

    // Everyone sees who flagged a post, and everyone's flags, newest first.
    assert_eq!(flagged_by(a.clone()).await, json!(["arturo"]));
    assert_eq!(flagged_by(b.clone()).await, json!(["arturo", "builder"]));
    let l = call(&r, Method::GET, "/api/flags", Some(AGENT), None)
        .await
        .json();
    let people = l["participants"].as_array().unwrap();
    assert_eq!(people.len(), 2);
    assert_eq!(people[0]["handle"], "arturo");
    let ids: Vec<&str> = people[0]["posts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p["id"].as_str().unwrap())
        .collect();
    assert_eq!(ids, vec![b.as_str(), a.as_str()]);
    let l = call(
        &r,
        Method::GET,
        "/api/flags?handle=builder",
        Some(ARTURO),
        None,
    )
    .await
    .json();
    assert_eq!(l["participants"][0]["posts"][0]["id"], json!(b));

    // In the profile, readable with Sideband stopped (C29).
    let n = app
        .db
        .call("read_note", json!({ "path": "Participants/arturo.md" }))
        .await
        .unwrap();
    let content = n["content"].as_str().unwrap();
    assert!(
        content.contains("flags:") && content.contains(&a),
        "{content}"
    );

    // Taken away: nothing recorded; the last one gone, so is the property.
    let x = flag(ARTURO, a.clone(), false).await;
    assert_eq!(x.json(), json!({ "flags": [b] }));
    assert_eq!(flagged_by(a.clone()).await, json!([]));
    flag(ARTURO, b.clone(), false).await;
    let n = app
        .db
        .call("read_note", json!({ "path": "Participants/arturo.md" }))
        .await
        .unwrap();
    assert!(!n["content"].as_str().unwrap().contains("flags"));

    // Refused: not a post id, no such post, no handle, no identity.
    let x = flag(ARTURO, "nope".into(), true).await;
    assert_eq!(x.status, 400);
    let x = flag(ARTURO, "01JF0000000000000000000000".into(), true).await;
    assert_eq!(x.status, 404);
    let x = call(
        &r,
        Method::POST,
        "/api/me/flags",
        None,
        Some(json!({ "post": a, "flagged": true })),
    )
    .await;
    assert_eq!(x.status, 401);

    // Over MCP: the same flags, and posts say who flagged them.
    let (e, x) = mcp(
        &r,
        Some(AGENT),
        "flag_post",
        json!({ "post": a, "flagged": true }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["flags"], json!([b, a]));
    let (e, x) = mcp(
        &r,
        Some(ARTURO),
        "list_flags",
        json!({ "handle": "builder" }),
    )
    .await;
    assert!(!e, "{x}");
    assert_eq!(x["participants"][0]["posts"][0]["id"], json!(a));
    assert_eq!(
        x["participants"][0]["posts"][0]["flagged_by"],
        json!(["builder"])
    );
    assert!(
        x["participants"][0]["posts"][0]["excerpt"].is_string(),
        "{x}"
    );
    let (_, x) = mcp(&r, Some(ARTURO), "get_post", json!({ "id": b })).await;
    assert_eq!(x["flagged_by"], json!(["builder"]));
}

/// A stand-in push service: keeps each message (path, headers, body) and answers `gone` with 410.
type Messages = Arc<std::sync::Mutex<Vec<(String, axum::http::HeaderMap, Vec<u8>)>>>;
async fn push_service() -> (String, Messages) {
    let got: Messages = Default::default();
    let g = got.clone();
    let app = Router::new().route(
        "/{device}",
        axum::routing::post(
            move |axum::extract::Path(d): axum::extract::Path<String>,
                  h: axum::http::HeaderMap,
                  b: axum::body::Bytes| {
                let g = g.clone();
                async move {
                    g.lock().unwrap().push((d.clone(), h, b.to_vec()));
                    if d == "gone" {
                        StatusCode::GONE
                    } else {
                        StatusCode::CREATED
                    }
                }
            },
        ),
    );
    let l = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}", l.local_addr().unwrap());
    tokio::spawn(async move { axum::serve(l, app).await.unwrap() });
    (url, got)
}

#[tokio::test]
async fn new_posts_are_pushed_to_peoples_devices() {
    use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
    use web_push_native::p256;
    const OTHER: &str = "55555555-5555-4555-8555-555555555555";
    let Some(v) = vault("push").await else { return };
    let (service, got) = push_service().await;
    let mut cfg = config(&v, "state.sqlite");
    cfg.push.delay_seconds = 1;
    cfg.push.services = vec![service.clone()];
    let (app, cursor) = sideband::start(cfg).await.unwrap();
    sideband::spawn_background(&app, cursor);
    let r = sideband::api::router(app.clone());
    onboard(&r, ARTURO, "arturo").await;
    onboard(&r, AGENT, "builder").await;
    onboard(&r, OTHER, "other").await;

    let secret = p256::SecretKey::from_slice(&[7; 32]).unwrap();
    let auth = [9u8; 16];
    let public = B64.encode(secret.public_key().to_sec1_bytes());
    // `to_sec1_bytes` may compress the point; either form is a key.
    let device = |path: &str, scope: &str| {
        json!({ "endpoint": format!("{service}/{path}"), "scope": scope, "language": "es",
                "keys": { "p256dh": public, "auth": B64.encode(auth) } })
    };
    let put = |user: &'static str, body: Value| {
        let r = r.clone();
        async move { call(&r, Method::PUT, "/api/me/push", Some(user), Some(body)).await }
    };
    let post = |user: &'static str, ch: &'static str, body: Value| {
        let r = r.clone();
        async move {
            let x = call(
                &r,
                Method::POST,
                &format!("/api/channels/{ch}/posts"),
                Some(user),
                Some(body),
            )
            .await;
            assert_eq!(x.status, 200, "{}", x.json());
            x.json()
        }
    };
    // The messages of one window, by device.
    let heard = || {
        let (got, secret) = (got.clone(), secret.clone());
        async move {
            tokio::time::sleep(Duration::from_millis(1900)).await;
            let mut out = std::collections::BTreeMap::new();
            for (d, h, b) in got.lock().unwrap().drain(..) {
                assert_eq!(h["content-encoding"], "aes128gcm");
                assert!(h["authorization"].to_str().unwrap().starts_with("vapid t="));
                let m = web_push_native::decrypt(b, &secret, &auth).unwrap();
                let m: Value = serde_json::from_slice(&m).unwrap();
                assert!(out.insert(d, m).is_none(), "two messages for one window");
            }
            out
        }
    };

    // The key, for people only.
    let x = call(&r, Method::GET, "/api/me/push", Some(ARTURO), None).await;
    assert_eq!(
        B64.decode(x.json()["key"].as_str().unwrap()).unwrap().len(),
        65
    );
    let x = call(&r, Method::GET, "/api/me/push", Some(AGENT), None).await;
    assert_eq!(x.json()["key"], Value::Null);
    assert_eq!(put(AGENT, device("agent", "all")).await.status, 403);

    // Only to push services, with real keys.
    let mut bad = device("x", "all");
    bad["endpoint"] = json!("http://127.0.0.1:1/x");
    assert_eq!(put(ARTURO, bad).await.status, 400);
    let mut bad = device("x", "all");
    bad["keys"]["auth"] = json!("AAAA");
    assert_eq!(put(ARTURO, bad).await.status, 400);
    assert_eq!(put(ARTURO, device("x", "some")).await.status, 400);

    for (u, d, s) in [
        (ARTURO, "phone", "all"),
        (ARTURO, "tablet", "mine"),
        (ARTURO, "gone", "all"),
        (OTHER, "other", "all"),
    ] {
        let x = put(u, device(d, s)).await;
        assert_eq!(x.status, 200, "{}", x.json());
    }

    // Everyone's devices but the author's own; those for mentions and replies hear nothing.
    let first = post(
        ARTURO,
        "general",
        json!({ "body": "Mine", "summary": "Mine" }),
    )
    .await;
    let h = heard().await;
    assert_eq!(h.keys().collect::<Vec<_>>(), ["other"]);
    assert_eq!(h["other"]["posts"][0]["text"], "Mine");
    assert_eq!(h["other"]["language"], "es");

    let long = post(
        AGENT,
        "general",
        json!({ "body": "**Bold** `x`. ".repeat(3000) }),
    )
    .await;
    let h = heard().await;
    assert_eq!(h.keys().collect::<Vec<_>>(), ["gone", "other", "phone"]);
    let p = &h["phone"];
    assert_eq!(p["count"], 1);
    assert_eq!(p["first"]["id"], long["id"]);
    assert_eq!(p["posts"][0]["author"], "builder");
    let text = p["posts"][0]["text"].as_str().unwrap();
    assert!(
        text.starts_with("Bold x.") && text.chars().count() <= 160,
        "{text}"
    );

    // A device its push service says is gone is forgotten. A mention and a reply, together, are
    // one message; a post deleted at once is not told of.
    post(
        AGENT,
        "general",
        json!({ "body": "a", "summary": "For you", "mentions": ["arturo"] }),
    )
    .await;
    let gone = post(AGENT, "general", json!({ "body": "b", "summary": "Oops" })).await;
    post(
        AGENT,
        "general",
        json!({ "body": "c", "summary": "Re", "reply_to": first["id"] }),
    )
    .await;
    let x = call(
        &r,
        Method::DELETE,
        &format!("/api/posts/{}", gone["id"].as_str().unwrap()),
        Some(AGENT),
        Some(json!({ "history": "keep" })),
    )
    .await;
    assert_eq!(x.status, 200, "{}", x.json());
    let h = heard().await;
    assert_eq!(h.keys().collect::<Vec<_>>(), ["other", "phone", "tablet"]);
    for d in ["phone", "tablet"] {
        assert_eq!(h[d]["count"], 2, "{}", h[d]);
        assert_eq!(h[d]["posts"][0]["text"], "For you");
        assert_eq!(h[d]["posts"][1]["text"], "Re");
    }

    // Read before the window closes: nothing to tell. Moved posts are nothing new either.
    let x = post(AGENT, "general", json!({ "body": "d" })).await;
    let read = json!({ "channels": { "general": x["seq"] } });
    call(&r, Method::POST, "/api/me/read", Some(ARTURO), Some(read)).await;
    let h = heard().await;
    assert_eq!(h.keys().collect::<Vec<_>>(), ["other"]);
    let c = json!({ "name": "elsewhere" });
    let y = call(&r, Method::POST, "/api/channels", Some(ARTURO), Some(c)).await;
    assert!(y.status.is_success(), "{}", y.json());
    let y = call(
        &r,
        Method::POST,
        &format!("/api/posts/{}/move", x["id"].as_str().unwrap()),
        Some(ARTURO),
        Some(json!({ "to": "elsewhere" })),
    )
    .await;
    assert_eq!(y.status, 200, "{}", y.json());
    assert!(heard().await.is_empty());

    // A muted channel is quiet on every device of theirs.
    let mute = json!({ "channel": "elsewhere", "muted": true });
    let x = call(
        &r,
        Method::PUT,
        "/api/me/push/muted",
        Some(ARTURO),
        Some(mute),
    )
    .await;
    assert_eq!(x.json()["muted"], json!(["elsewhere"]));
    post(
        AGENT,
        "elsewhere",
        json!({ "body": "e", "mentions": ["arturo"] }),
    )
    .await;
    assert_eq!(heard().await.keys().collect::<Vec<_>>(), ["other"]);

    // One can't turn off someone else's device; signing out ends those of its session.
    let e = json!({ "endpoint": format!("{service}/phone") });
    call(&r, Method::DELETE, "/api/me/push", Some(OTHER), Some(e)).await;
    let e = json!({ "endpoint": format!("{service}/other") });
    call(&r, Method::DELETE, "/api/me/push", Some(OTHER), Some(e)).await;
    post(AGENT, "general", json!({ "body": "f" })).await;
    assert_eq!(heard().await.keys().collect::<Vec<_>>(), ["phone"]);
    let x = send(
        &r,
        Method::POST,
        "/logout",
        None,
        &[
            ("x-auth-operation", "logout"),
            ("x-auth-result", "success"),
            (
                "x-auth-ended-session-id",
                "33333333-3333-4333-8333-333333333333",
            ),
        ],
        Body::empty(),
    )
    .await;
    assert_eq!(x.status, 303);
    post(AGENT, "general", json!({ "body": "g" })).await;
    assert!(heard().await.is_empty());
}

//! The web client's page, its assets, and LoginProxy's login and logout endpoints (D11, D12).
//!
//! `index.html` is served per request with a fresh script nonce in its CSP (D12). The login
//! page is Sideband's, since LoginProxy's cookies are host-only; LoginProxy performs the login
//! before forwarding `POST /login`, and Sideband only answers with a redirect.

use std::path::PathBuf;

use axum::body::Bytes;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use rand::RngCore;

use crate::app::Shared;

fn nonce() -> String {
    let mut b = [0u8; 18];
    rand::rng().fill_bytes(&mut b);
    use base64::Engine;
    base64::engine::general_purpose::STANDARD.encode(b)
}

/// The page's CSP. `tiles`: the origin of channel maps' tiles (D23), the only other place
/// the page may load from.
pub fn page_csp(nonce: &str, tiles: Option<&str>) -> String {
    let tiles = tiles.map(|t| format!(" {t}")).unwrap_or_default();
    format!(
        "default-src 'self'; script-src 'nonce-{nonce}' 'strict-dynamic'; style-src 'self'; \
         img-src 'self' data: blob:{tiles}; media-src 'self' blob:; frame-src 'self'; object-src 'none'; \
         base-uri 'none'; form-action 'self'; frame-ancestors 'none'; worker-src 'none'"
    )
}

/// Shown when no web client is configured: enough to sign in and out while the client is built.
const PLACEHOLDER: &str = r#"<!doctype html>
<html lang="en"><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>Sideband</title>
<h1>Sideband</h1>
<p>The server is running. The web client is not installed (<code>[server] web</code>).</p>
<form method="post" action="/login">
  <p><label>Username <input name="username" autocomplete="username"></label>
  <p><label>Password <input name="password" type="password" autocomplete="current-password"></label>
  <p><button>Sign in</button>
</form>
<form method="post" action="/logout"><p><button>Sign out</button></form>
<p>The JSON API is under <code>/api/</code>: start with <code>/api/me</code>.
</html>
"#;

/// The page for every client route (`/`, `/login`, `/c/…`, `/vault/…`).
pub async fn index(State(app): State<Shared>) -> Response {
    let n = nonce();
    let html = match &app.cfg.server.web {
        Some(dir) => match tokio::fs::read_to_string(dir.join("index.html")).await {
            Ok(t) => t.replace("<script", &format!("<script nonce=\"{n}\"")),
            Err(e) => {
                tracing::error!("{}: {e}", dir.join("index.html").display());
                return (StatusCode::SERVICE_UNAVAILABLE, "the web client is missing")
                    .into_response();
            }
        },
        None => PLACEHOLDER.to_string(),
    };
    let mut r = html.into_response();
    let h = r.headers_mut();
    h.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/html; charset=utf-8"),
    );
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    h.insert(header::X_FRAME_OPTIONS, HeaderValue::from_static("DENY"));
    if let Ok(v) = HeaderValue::from_str(&page_csp(&n, app.cfg.maps.origin().as_deref())) {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    r
}

/// `/assets/<file>`: the web client's built files (hashed names, so cached for good).
pub async fn asset(State(app): State<Shared>, Path(name): Path<String>) -> Response {
    let Some(dir) = &app.cfg.server.web else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let ok = !name.is_empty()
        && name
            .split('/')
            .all(|s| !s.is_empty() && !s.starts_with('.'))
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"-_./".contains(&b));
    if !ok {
        return StatusCode::NOT_FOUND.into_response();
    }
    let path: PathBuf = dir.join("assets").join(&name);
    let ty = match name.rsplit_once('.').map(|(_, e)| e) {
        Some("js" | "mjs") => "text/javascript",
        Some("css") => "text/css",
        Some("svg") => "image/svg+xml",
        Some("png") => "image/png",
        Some("ico") => "image/x-icon",
        Some("woff2") => "font/woff2",
        Some("woff") => "font/woff",
        Some("json" | "map") => "application/json",
        _ => "application/octet-stream",
    };
    match tokio::fs::read(&path).await {
        Ok(b) => {
            let mut r = b.into_response();
            let h = r.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ty));
            h.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            h.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            );
            r
        }
        Err(_) => StatusCode::NOT_FOUND.into_response(),
    }
}

/// A `next` that may be redirected to: a plain path on this site (LoginProxy PROTOCOL.md).
pub fn local_path(next: &str) -> Option<&str> {
    let ok = next.starts_with('/')
        && !next.starts_with("//")
        && next.len() <= 2000
        && !next.chars().any(|c| c.is_control() || c == '\\');
    ok.then_some(next)
}

fn form_field(h: &HeaderMap, body: &[u8], key: &str) -> Option<String> {
    let ty = h
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .unwrap_or("");
    if ty.starts_with("application/json") {
        let v: serde_json::Value = serde_json::from_slice(body).ok()?;
        return v[key].as_str().map(String::from);
    }
    url::form_urlencoded::parse(body)
        .find(|(k, _)| k == key)
        .map(|(_, v)| v.into_owned())
}

fn see_other(to: &str) -> Response {
    let mut r = StatusCode::SEE_OTHER.into_response();
    if let Ok(v) = HeaderValue::from_str(to) {
        r.headers_mut().insert(header::LOCATION, v);
    }
    r.headers_mut()
        .insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    r
}

fn operation(h: &HeaderMap) -> Option<&str> {
    h.get("x-auth-operation").and_then(|v| v.to_str().ok())
}

fn wants_json(h: &HeaderMap) -> bool {
    h.get(header::ACCEPT)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|a| a.contains("application/json"))
}

/// `POST /login`, after LoginProxy has tried the credentials.
pub async fn login(h: HeaderMap, body: Bytes) -> Response {
    if operation(&h) != Some("login") {
        // Didn't pass LoginProxy's endpoint handling: misconfigured.
        tracing::error!("POST /login without X-Auth-Operation: check LoginProxy's endpoints");
        return (StatusCode::BAD_REQUEST, "login is handled by LoginProxy").into_response();
    }
    let ok = h.get("x-auth-result").and_then(|v| v.to_str().ok()) == Some("success");
    let next = form_field(&h, &body, "next");
    let next = next.as_deref().and_then(local_path).unwrap_or("/");
    if wants_json(&h) {
        let status = if ok {
            StatusCode::OK
        } else {
            StatusCode::UNAUTHORIZED
        };
        return (
            status,
            axum::Json(serde_json::json!({ "ok": ok, "next": next })),
        )
            .into_response();
    }
    if ok {
        see_other(next)
    } else {
        let enc: String = url::form_urlencoded::byte_serialize(next.as_bytes()).collect();
        see_other(&format!("/login?error=1&next={enc}"))
    }
}

/// `POST /logout`, after LoginProxy has ended the session.
pub async fn logout(h: HeaderMap) -> Response {
    if operation(&h) != Some("logout") {
        tracing::error!("POST /logout without X-Auth-Operation: check LoginProxy's endpoints");
        return (StatusCode::BAD_REQUEST, "logout is handled by LoginProxy").into_response();
    }
    if wants_json(&h) {
        return axum::Json(serde_json::json!({ "ok": true })).into_response();
    }
    see_other("/login")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn next_is_a_local_path() {
        assert_eq!(local_path("/c/general"), Some("/c/general"));
        for bad in [
            "//evil.example",
            "https://evil.example",
            "/\t/evil",
            "/\\evil",
            "c/general",
        ] {
            assert_eq!(local_path(bad), None, "{bad}");
        }
    }
}

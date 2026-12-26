//! The web client's page, its assets, and LoginProxy's login and logout endpoints (D11, D12).
//!
//! `index.html` is served per request with a fresh script nonce in its CSP (D12). The login
//! page is Sideband's, since LoginProxy's cookies are host-only; LoginProxy performs the login
//! before forwarding `POST /login`, and Sideband only answers with a redirect: to `next`, or,
//! in a realm with multi-factor authentication, to the step of `/login` that comes next.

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

/// The service worker (D35): it shows notifications and opens the post one is about.
const WORKER: &str = "sw.js";

pub fn page_csp(nonce: &str) -> String {
    format!(
        "default-src 'self'; script-src 'nonce-{nonce}' 'strict-dynamic'; style-src 'self'; \
         img-src 'self' data: blob:; media-src 'self' blob:; frame-src 'self'; object-src 'none'; \
         base-uri 'none'; form-action 'self'; frame-ancestors 'none'; worker-src 'self'"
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
    let html = app.branding.read().unwrap().apply_to_page(html);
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
    if let Ok(v) = HeaderValue::from_str(&page_csp(&n)) {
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
        Some("webmanifest") => "application/manifest+json",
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
            // Files with fixed names (web/public) are checked again each time.
            let fixed =
                name == WORKER || name.ends_with(".webmanifest") || name.starts_with("icon-");
            h.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static(if fixed {
                    "no-cache"
                } else {
                    "public, max-age=31536000, immutable"
                }),
            );
            if name == WORKER {
                // Under /assets/, which LoginProxy serves without a session, it may still act
                // for the whole site. It loads only its notifications' icons.
                h.insert("service-worker-allowed", HeaderValue::from_static("/"));
                h.insert(
                    header::CONTENT_SECURITY_POLICY,
                    HeaderValue::from_static("default-src 'none'; img-src 'self'"),
                );
            }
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

fn header_str<'a>(h: &'a HeaderMap, name: &str) -> Option<&'a str> {
    h.get(name).and_then(|v| v.to_str().ok())
}

/// Where the browser goes after a login step, by LoginProxy's answer (its PROTOCOL.md,
/// "Multi-factor authentication"). A path on `/login` carries the step to show and the error;
/// `next` is appended by the caller.
#[derive(Debug, PartialEq)]
enum Outcome {
    /// Signed in. With MFA, after an enrollment, the recovery codes are to be shown first.
    SignedIn { recovery_codes: bool },
    /// A code from the authenticator app is needed (`code`) or one is to be set up (`enroll`).
    Pending(&'static str),
    /// Back to a step of `/login`, with an error: (step, error).
    Failed(Option<&'static str>, &'static str),
}

fn outcome(h: &HeaderMap, step: Option<&str>) -> Outcome {
    match header_str(h, "x-auth-result") {
        Some("success") => Outcome::SignedIn {
            recovery_codes: header_str(h, "x-auth-recovery-codes") == Some("available"),
        },
        Some("pending") => match header_str(h, "x-auth-pending") {
            Some("totp_enrollment") => Outcome::Pending("enroll"),
            _ => Outcome::Pending("code"),
        },
        _ => match header_str(h, "x-auth-result-reason") {
            // A wrong code: the same step again. LoginProxy's answer does not name the step,
            // so the form says which one it was.
            Some("invalid_code") => Outcome::Failed(
                Some(if step == Some("enroll") {
                    "enroll"
                } else {
                    "code"
                }),
                "code",
            ),
            Some("pending_expired") => Outcome::Failed(None, "expired"),
            Some("enrollment_closed") => Outcome::Failed(None, "closed"),
            Some("invalid_invitation") => Outcome::Failed(Some("invitation"), "invitation"),
            _ => Outcome::Failed(None, "1"),
        },
    }
}

/// `POST /login`, after LoginProxy has tried the credentials, or a code (multi-factor
/// authentication). LoginProxy removes the credentials; `next` and `step` are the form's own.
pub async fn login(h: HeaderMap, body: Bytes) -> Response {
    if operation(&h) != Some("login") {
        // Didn't pass LoginProxy's endpoint handling: misconfigured.
        tracing::error!("POST /login without X-Auth-Operation: check LoginProxy's endpoints");
        return (StatusCode::BAD_REQUEST, "login is handled by LoginProxy").into_response();
    }
    let next = form_field(&h, &body, "next");
    let next = next.as_deref().and_then(local_path).unwrap_or("/");
    let step = form_field(&h, &body, "step");
    let out = outcome(&h, step.as_deref());
    if wants_json(&h) {
        let (status, v) = match out {
            Outcome::SignedIn { recovery_codes } => (
                StatusCode::OK,
                serde_json::json!({ "ok": true, "next": next, "recovery_codes": recovery_codes }),
            ),
            Outcome::Pending(p) => (
                StatusCode::OK,
                serde_json::json!({ "ok": false, "next": next, "pending": p }),
            ),
            Outcome::Failed(_, e) => (
                StatusCode::UNAUTHORIZED,
                serde_json::json!({ "ok": false, "next": next, "error": e }),
            ),
        };
        return (status, axum::Json(v)).into_response();
    }
    let enc: String = url::form_urlencoded::byte_serialize(next.as_bytes()).collect();
    match out {
        Outcome::SignedIn {
            recovery_codes: false,
        } => see_other(next),
        Outcome::SignedIn {
            recovery_codes: true,
        } => see_other(&format!("/login?step=recovery-codes&next={enc}")),
        Outcome::Pending(p) => see_other(&format!("/login?step={p}&next={enc}")),
        Outcome::Failed(Some(p), e) => see_other(&format!("/login?step={p}&error={e}&next={enc}")),
        Outcome::Failed(None, e) => see_other(&format!("/login?error={e}&next={enc}")),
    }
}

/// `POST /logout`, after LoginProxy has ended the session. Its device isn't notified any more
/// (D35).
pub async fn logout(State(app): State<Shared>, h: HeaderMap) -> Response {
    if operation(&h) != Some("logout") {
        tracing::error!("POST /logout without X-Auth-Operation: check LoginProxy's endpoints");
        return (StatusCode::BAD_REQUEST, "logout is handled by LoginProxy").into_response();
    }
    if let Some(s) = header_str(&h, "x-auth-ended-session-id")
        && let Ok(s) = crate::identity::parse_uuid(s)
        && let Err(e) = app.st.drop_push_session(&s)
    {
        tracing::warn!("forgetting the device of an ended session: {e:#}");
    }
    if wants_json(&h) {
        return axum::Json(serde_json::json!({ "ok": true })).into_response();
    }
    see_other("/login")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn headers(pairs: &[(&'static str, &'static str)]) -> HeaderMap {
        let mut h = HeaderMap::new();
        for (k, v) in pairs {
            h.insert(*k, HeaderValue::from_static(v));
        }
        h
    }

    #[test]
    fn login_outcomes() {
        let o = |pairs: &[(&'static str, &'static str)], step| outcome(&headers(pairs), step);
        assert_eq!(
            o(&[("x-auth-result", "success")], None),
            Outcome::SignedIn {
                recovery_codes: false
            }
        );
        assert_eq!(
            o(
                &[
                    ("x-auth-result", "success"),
                    ("x-auth-recovery-codes", "available")
                ],
                Some("enroll")
            ),
            Outcome::SignedIn {
                recovery_codes: true
            }
        );
        assert_eq!(
            o(
                &[("x-auth-result", "pending"), ("x-auth-pending", "totp")],
                None
            ),
            Outcome::Pending("code")
        );
        assert_eq!(
            o(
                &[
                    ("x-auth-result", "pending"),
                    ("x-auth-pending", "totp_enrollment")
                ],
                Some("code")
            ),
            Outcome::Pending("enroll")
        );
        let fail = |reason: &'static str, step| {
            o(
                &[
                    ("x-auth-result", "failure"),
                    ("x-auth-result-reason", reason),
                ],
                step,
            )
        };
        assert_eq!(
            fail("invalid_code", Some("code")),
            Outcome::Failed(Some("code"), "code")
        );
        assert_eq!(
            fail("invalid_code", Some("enroll")),
            Outcome::Failed(Some("enroll"), "code")
        );
        // A step the form made up is not repeated.
        assert_eq!(
            fail("invalid_code", Some("<x>")),
            Outcome::Failed(Some("code"), "code")
        );
        assert_eq!(
            fail("pending_expired", Some("code")),
            Outcome::Failed(None, "expired")
        );
        assert_eq!(
            fail("enrollment_closed", None),
            Outcome::Failed(None, "closed")
        );
        assert_eq!(
            fail("invalid_invitation", Some("invitation")),
            Outcome::Failed(Some("invitation"), "invitation")
        );
        assert_eq!(
            fail("invalid_credentials", None),
            Outcome::Failed(None, "1")
        );
        assert_eq!(o(&[], None), Outcome::Failed(None, "1"));
    }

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

//! `GET`/`HEAD /files/<path>`: vault files to browsers, through Sideband (D9, D12).
//!
//! Streamed from VaultDB with the token; `Range`, `If-Range`, `If-None-Match`, `rev` and
//! `size` pass up. Sideband sets the headers that keep a file from acting on its origin
//! itself, rather than trusting them to arrive from VaultDB: a sandboxing CSP, `nosniff`,
//! `no-referrer`, `Cross-Origin-Resource-Policy: same-origin`, and a content type from its
//! own policy, so an uploaded `.js` or `.css` can never be used as the page's script or style.

use std::collections::HashMap;

use axum::body::Body;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderName, HeaderValue, Method, header};
use axum::response::{IntoResponse, Response};

use crate::app::{ApiError, Shared};
use crate::identity::Caller;
use crate::names::safe_vault_path;
use crate::render::encode_path;

/// The policy on every file response (spike 4): no script, no plugins, no requests.
pub const SANDBOX_CSP: &str =
    "default-src 'none'; img-src data:; style-src 'unsafe-inline'; sandbox";

/// What a file response may carry back from VaultDB. Type and disposition are Sideband's.
const PASSED: &[&str] = &[
    "content-length",
    "content-range",
    "accept-ranges",
    "etag",
    "cache-control",
    "last-modified",
    "x-vaultdb-revision",
    "x-vaultdb-scaled",
];

/// Types a browser shows; everything else is an inert download (D12).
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

/// A name whose type, as VaultDB gives it, is one a browser shows (`inline_type`).
fn inline_ext(path: &str) -> bool {
    let ext = path
        .rsplit('/')
        .next()
        .and_then(|n| n.rsplit_once('.'))
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "webp"
            | "avif"
            | "svg"
            | "pdf"
            | "txt"
            | "md"
            | "csv"
            | "mp4"
            | "m4v"
            | "webm"
            | "mov"
            | "mp3"
            | "m4a"
            | "ogg"
            | "oga"
            | "opus"
            | "wav"
            | "flac"
    )
}

/// The security headers every file response gets.
pub fn protect(h: &mut HeaderMap) {
    h.insert(
        header::CONTENT_SECURITY_POLICY,
        HeaderValue::from_static(SANDBOX_CSP),
    );
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("no-referrer"),
    );
    h.insert(
        HeaderName::from_static("cross-origin-resource-policy"),
        HeaderValue::from_static("same-origin"),
    );
}

fn attachment(name: &str) -> HeaderValue {
    HeaderValue::from_str(&format!(
        "attachment; filename*=UTF-8''{}",
        encode_path(name)
    ))
    .unwrap_or(HeaderValue::from_static("attachment"))
}

pub async fn get_file(
    State(app): State<Shared>,
    _caller: Caller,
    method: Method,
    Path(path): Path<String>,
    Query(q): Query<HashMap<String, String>>,
    h: HeaderMap,
) -> Result<Response, ApiError> {
    if !safe_vault_path(&path) {
        return Err(ApiError::not_found("no such file"));
    }
    let mut url = app.db.file_url(&path);
    if let Some(r) = q.get("rev") {
        if r.is_empty()
            || r.len() > 128
            || !r.bytes().all(|c| c.is_ascii_alphanumeric() || c == b':')
        {
            return Err(ApiError::bad("bad rev"));
        }
        url.query_pairs_mut().append_pair("rev", r);
    }
    if let Some(s) = q.get("size") {
        let n: u32 = s.parse().map_err(|_| ApiError::bad("bad size"))?;
        url.query_pairs_mut().append_pair("size", &n.to_string());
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
        .await?;
    let status = resp.status();
    let mut out = HeaderMap::new();
    for n in PASSED {
        for v in resp.headers().get_all(*n) {
            out.append(HeaderName::from_static(n), v.clone());
        }
    }
    protect(&mut out);
    let ty = resp.headers().get(header::CONTENT_TYPE).cloned();
    let essence = ty
        .as_ref()
        .and_then(|v| v.to_str().ok())
        .and_then(|s| s.split(';').next())
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if status.as_u16() == 304 {
        // A browser merges a 304's headers into the copy it keeps, so no type here (VaultDB
        // sends none) and a disposition only to restore `inline` where an earlier 304 of
        // Sideband's had stored `attachment` (a cached PDF became a download: a blank frame).
        if inline_ext(&path) && !q.contains_key("download") {
            out.insert(
                header::CONTENT_DISPOSITION,
                HeaderValue::from_static("inline"),
            );
        }
    } else if !status.is_success() {
        // VaultDB's JSON error, passed on.
        out.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/json"),
        );
    } else if inline_type(&essence) && !q.contains_key("download") {
        if let Some(t) = ty {
            out.insert(header::CONTENT_TYPE, t);
        }
    } else {
        let name = path.rsplit('/').next().unwrap_or("file");
        let t = if inline_type(&essence) {
            ty.unwrap_or(HeaderValue::from_static("application/octet-stream"))
        } else {
            HeaderValue::from_static("application/octet-stream")
        };
        out.insert(header::CONTENT_TYPE, t);
        out.insert(header::CONTENT_DISPOSITION, attachment(name));
    }
    Ok((status, out, Body::from_stream(resp.bytes_stream())).into_response())
}

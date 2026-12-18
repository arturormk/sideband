//! Uploading attachments into a draft (D7, D9): Sideband's own tus endpoint relayed to
//! VaultDB's `/uploads`, or one `PUT`. Sideband chooses every path
//! (`Attachments/<YYYY-MM>/<draft>/<name>`, D18), refuses more than 4 GiB before forwarding a
//! byte, and keeps VaultDB's upload id with its owner, so only the owner can continue,
//! query or cancel it. Uploads never replace a file.

use std::collections::HashMap;
use std::time::Duration;

use axum::Json;
use axum::body::Body;
use axum::extract::{Path, State};
use axum::http::{HeaderMap, HeaderValue, Method, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as B64;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Shared, now};
use crate::names;
use crate::participants::Member;
use crate::posts::{attachments_dir, own_draft};
use crate::render::encode_path;
use crate::state::{DraftFile, Upload};
use crate::vaultdb::MAX_UPLOAD;

const TUS_HEADERS: &[&str] = &[
    "upload-offset",
    "upload-length",
    "upload-expires",
    "cache-control",
];

/// Record an upload that VaultDB committed: it belongs to its draft now.
pub fn committed(app: &App, u: &Upload, revision: &str) -> anyhow::Result<()> {
    app.st.set_upload(&u.id, "done", Some(revision))?;
    app.st.write_done(&u.path, revision)?;
    if !app
        .st
        .draft_files(&u.draft_id)?
        .iter()
        .any(|f| f.path == u.path)
    {
        app.st.add_draft_file(
            &u.draft_id,
            &DraftFile {
                name: u.name.clone(),
                kind: "binary".into(),
                path: u.path.clone(),
                revision: Some(revision.to_string()),
                content: None,
            },
        )?;
    }
    app.files.write().unwrap().insert(u.path.clone());
    Ok(())
}

/// The draft's path for a new file, refusing a name it already has.
fn new_path(app: &App, draft: &crate::state::Draft, raw_name: &str) -> ApiResult<(String, String)> {
    let name = names::file_name(raw_name).map_err(|e| ApiError::bad(e.to_string()))?;
    if name.to_ascii_lowercase().ends_with(".md") {
        return Err(ApiError::bad(
            "Markdown documents are sent with the post, not uploaded",
        ));
    }
    let taken = app
        .st
        .draft_files(&draft.id)?
        .iter()
        .any(|f| f.name.eq_ignore_ascii_case(&name))
        || app
            .st
            .draft_uploads(&draft.id)?
            .iter()
            .any(|u| u.status != "cancelled" && u.name.eq_ignore_ascii_case(&name));
    if taken {
        return Err(ApiError::new(
            409,
            "exists",
            format!("the draft already has {name}"),
        ));
    }
    Ok((format!("{}/{name}", attachments_dir(&draft.id)), name))
}

fn file_json(name: &str, path: &str, revision: &str) -> Value {
    json!({ "name": name, "path": path, "revision": revision,
            "url": format!("/files/{}", encode_path(path)) })
}

// --- drafts ------------------------------------------------------------------

pub async fn get_draft(app: &App, m: &Member, id: &str) -> ApiResult<Value> {
    let d = own_draft(app, m, id)?;
    let (files, uploading) = crate::posts::draft_files(app, id).await?;
    let files: Vec<Value> = files
        .iter()
        .map(|f| file_json(&f.name, &f.path, f.revision.as_deref().unwrap_or("")))
        .collect();
    Ok(
        json!({ "id": d.id, "channel": d.channel, "created": d.created,
               "files": files, "uploading": uploading }),
    )
}

/// `PUT /api/drafts/{id}/files/{name}`: one request, all or nothing (D9).
pub async fn put_file(
    State(app): State<Shared>,
    m: Member,
    Path((id, raw_name)): Path<(String, String)>,
    h: HeaderMap,
    body: Body,
) -> ApiResult<Json<Value>> {
    let d = own_draft(&app, &m, &id)?;
    let len: u64 = h
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok()?.parse().ok())
        .ok_or_else(|| ApiError::new(411, "length_required", "Content-Length is required"))?;
    if len > MAX_UPLOAD {
        return Err(ApiError::new(
            413,
            "too_large",
            "file too large: the limit is 4 GiB",
        ));
    }
    let (path, name) = new_path(&app, &d, &raw_name)?;
    app.st.write_in_flight(&path, &now())?;
    let stream = reqwest::Body::wrap_stream(body.into_data_stream());
    match app.db.put_new_stream(&path, len, stream).await {
        Ok(v) => {
            let rev = v["revision"].as_str().unwrap_or_default().to_string();
            app.st.write_done(&path, &rev)?;
            app.st.add_draft_file(
                &id,
                &DraftFile {
                    name: name.clone(),
                    kind: "binary".into(),
                    path: path.clone(),
                    revision: Some(rev.clone()),
                    content: None,
                },
            )?;
            app.files.write().unwrap().insert(path.clone());
            Ok(Json(file_json(&name, &path, &rev)))
        }
        Err(e) => {
            if e.definitely_not_applied() {
                app.st.write_abandoned(&path)?;
            }
            Err(e.into())
        }
    }
}

/// Remove a file from an open draft: deleted for good, not into the vault's `.trash/` (D19:
/// a file taken back may be one that must not stay).
pub async fn delete_file(app: &App, m: &Member, id: &str, name: &str) -> ApiResult<()> {
    own_draft(app, m, id)?;
    let f = app
        .st
        .draft_files(id)?
        .into_iter()
        .find(|f| f.name == name)
        .ok_or_else(|| ApiError::not_found("no such file in the draft"))?;
    delete_for_good(app, &f.path, f.revision.as_deref()).await?;
    app.st.remove_draft_file(id, name)?;
    Ok(())
}

async fn delete_for_good(app: &App, path: &str, revision: Option<&str>) -> ApiResult<()> {
    let mut args = json!({ "path": path, "permanent": true });
    if let Some(r) = revision {
        args["expected_revision"] = json!(r);
    }
    app.st.write_in_flight(path, &now())?;
    match app.db.write("delete_note", args).await {
        Ok(_) => {
            app.st.write_done(path, "deleted")?;
            app.files.write().unwrap().remove(path);
            Ok(())
        }
        Err(e) if e.kind() == "not_found" => {
            app.st.write_abandoned(path)?;
            Ok(())
        }
        Err(e) => {
            if e.definitely_not_applied() {
                app.st.write_abandoned(path)?;
            }
            Err(e.into())
        }
    }
}

/// Abandon a draft: its files are deleted for good, its uploads cancelled.
pub async fn discard(app: &App, id: &str, status: &str) -> ApiResult<usize> {
    let mut n = 0;
    for u in app.st.draft_uploads(id)? {
        if u.status == "open" {
            let _ = app
                .db
                .send_authed(|t| {
                    app.db
                        .http()
                        .delete(app.db.url(&format!("uploads/{}", u.id)))
                        .bearer_auth(t)
                        .header("tus-resumable", "1.0.0")
                })
                .await;
            app.st.set_upload(&u.id, "cancelled", None)?;
            app.st.write_abandoned(&u.path)?;
        }
    }
    let (files, _) = crate::posts::draft_files(app, id).await?;
    for f in files.iter().filter(|f| f.kind == "binary") {
        delete_for_good(app, &f.path, f.revision.as_deref()).await?;
        n += 1;
    }
    app.st.set_draft_status(id, status)?;
    Ok(n)
}

/// Drafts left open longer than `draft_hours` are discarded, hourly.
pub async fn expire_drafts(app: Shared) {
    loop {
        let hours = app.cfg.limits.draft_hours as i64;
        let cutoff = (chrono::Utc::now() - chrono::Duration::hours(hours))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        match app.st.stale_drafts(&cutoff) {
            Ok(ids) => {
                for id in ids {
                    match discard(&app, &id, "expired").await {
                        Ok(n) => tracing::info!("draft {id} expired; {n} file(s) deleted"),
                        Err(e) => tracing::warn!("draft {id}: could not expire: {}", e.message),
                    }
                }
            }
            Err(e) => tracing::warn!("listing stale drafts: {e:#}"),
        }
        let week = (chrono::Utc::now() - chrono::Duration::days(8))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        if let Err(e) = app.st.prune_own_writes(&week) {
            tracing::warn!("pruning own writes: {e:#}");
        }
        tokio::time::sleep(Duration::from_secs(3600)).await;
    }
}

// --- tus ---------------------------------------------------------------------

fn tus_err(status: u16, kind: &str, message: &str) -> Response {
    let mut r = ApiError::new(status, kind, message).into_response();
    r.headers_mut()
        .insert("tus-resumable", HeaderValue::from_static("1.0.0"));
    r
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
            let v = String::from_utf8(B64.decode(it.next().unwrap_or("")).ok()?).ok()?;
            Some((k, v))
        })
        .collect()
}

fn header_u64(h: &HeaderMap, n: &str) -> Option<u64> {
    h.get(n)?.to_str().ok()?.parse().ok()
}

fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 128
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || c == b'-' || c == b'_')
}

/// `OPTIONS /uploads`: answered here.
pub async fn tus_options() -> Response {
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
    (StatusCode::NO_CONTENT, out).into_response()
}

/// `POST /uploads`: metadata `draft` and `filename`; Sideband builds the path.
pub async fn tus_create(
    State(app): State<Shared>,
    m: Member,
    h: HeaderMap,
    body: Body,
) -> Response {
    if !tus_resumable(&h) {
        return tus_err(412, "bad_request", "Tus-Resumable 1.0.0 required");
    }
    if h.contains_key("upload-defer-length") {
        return tus_err(400, "bad_request", "Upload-Defer-Length is not supported");
    }
    let Some(len) = header_u64(&h, "upload-length") else {
        return tus_err(400, "bad_request", "Upload-Length required");
    };
    if len > MAX_UPLOAD {
        return tus_err(413, "too_large", "file too large: the limit is 4 GiB"); // D7: final
    }
    let meta = parse_metadata(&h);
    let (Some(draft_id), Some(raw_name)) = (meta.get("draft"), meta.get("filename")) else {
        return tus_err(
            400,
            "bad_request",
            "metadata draft and filename are required",
        );
    };
    let draft = match own_draft(&app, &m, draft_id) {
        Ok(d) => d,
        Err(e) => return tus_err(e.status, &e.kind, &e.message),
    };
    let (path, name) = match new_path(&app, &draft, raw_name) {
        Ok(x) => x,
        Err(e) => return tus_err(e.status, &e.kind, &e.message),
    };
    let token = app.db.token().await;
    let mut r = app
        .db
        .http()
        .post(app.db.url("uploads"))
        .bearer_auth(token)
        .header("tus-resumable", "1.0.0")
        .header("upload-length", len)
        .header("upload-metadata", format!("path {}", B64.encode(&path)));
    if h.get(header::CONTENT_TYPE).and_then(|v| v.to_str().ok())
        == Some("application/offset+octet-stream")
    {
        for n in [header::CONTENT_TYPE, header::CONTENT_LENGTH] {
            if let Some(v) = h.get(&n) {
                r = r.header(n, v.clone());
            }
        }
        r = r.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    let resp = match r.send().await {
        Ok(r) => r,
        Err(_) => return tus_err(503, "unavailable", "the vault is unavailable"),
    };
    let user = m.caller.user_id.clone();
    relay(&app, resp, |app, resp| {
        let loc = resp.headers().get(header::LOCATION)?.to_str().ok()?;
        let id = loc.split('?').next()?.rsplit('/').next()?.to_string();
        if !valid_id(&id) {
            return None;
        }
        let u = Upload {
            id: id.clone(),
            user_id: user,
            draft_id: draft.id.clone(),
            name,
            path: path.clone(),
            length: len,
            created: now(),
            revision: None,
            status: "open".into(),
        };
        app.st.add_upload(&u).ok()?;
        app.st.write_in_flight(&path, &now()).ok()?;
        // Created with its whole body at once: already committed.
        if let Some(rev) = resp
            .headers()
            .get("x-vaultdb-revision")
            .and_then(|v| v.to_str().ok())
        {
            committed(app, &u, rev).ok()?;
        }
        Some(id)
    })
    .await
}

/// `HEAD`, `PATCH`, `DELETE`, `GET /uploads/{id}`: only by its owner.
pub async fn tus_item(
    State(app): State<Shared>,
    m: Member,
    method: Method,
    Path(id): Path<String>,
    h: HeaderMap,
    body: Body,
) -> Response {
    let u = match valid_id(&id).then(|| app.st.upload(&id)).transpose() {
        Ok(Some(Some(u))) if u.user_id == m.caller.user_id => u,
        _ => return tus_err(404, "not_found", "no such upload"),
    };
    if method != Method::GET && !tus_resumable(&h) {
        return tus_err(412, "bad_request", "Tus-Resumable 1.0.0 required");
    }
    if method == Method::PATCH && u.status != "open" {
        return tus_err(404, "not_found", "the upload is finished");
    }
    let token = app.db.token().await;
    let mut r = app
        .db
        .http()
        .request(method.clone(), app.db.url(&format!("uploads/{id}")))
        .bearer_auth(token)
        .header("tus-resumable", "1.0.0");
    if method == Method::PATCH {
        for n in ["upload-offset", "content-type", "content-length"] {
            if let Some(v) = h.get(n) {
                r = r.header(n, v.clone());
            }
        }
        r = r.body(reqwest::Body::wrap_stream(body.into_data_stream()));
    }
    let resp = match r.send().await {
        Ok(r) => r,
        Err(_) => return tus_err(503, "unavailable", "the vault is unavailable"),
    };
    let deleting = method == Method::DELETE;
    relay(&app, resp, move |app, resp| {
        if deleting {
            app.st.set_upload(&u.id, "cancelled", None).ok()?;
            app.st.write_abandoned(&u.path).ok()?;
        } else if let Some(rev) = resp
            .headers()
            .get("x-vaultdb-revision")
            .and_then(|v| v.to_str().ok())
        {
            // The piece that completed the upload: VaultDB committed the file.
            committed(app, &u, rev).ok()?;
        }
        Some(u.id.clone())
    })
    .await
}

/// Pass a tus answer back. On success, `on_ok` records what Sideband needs and names the
/// upload. A 401 means VaultDB's token was rotated: read it again and answer 503, which
/// tus clients retry.
async fn relay(
    app: &Shared,
    resp: reqwest::Response,
    on_ok: impl FnOnce(&App, &reqwest::Response) -> Option<String>,
) -> Response {
    let status = resp.status();
    if status == StatusCode::UNAUTHORIZED {
        let _ = app.db.refresh_token().await;
        return tus_err(503, "busy", "try again");
    }
    let mut out = HeaderMap::new();
    for n in TUS_HEADERS {
        if let Some(v) = resp.headers().get(*n) {
            out.insert(*n, v.clone());
        }
    }
    out.insert("tus-resumable", HeaderValue::from_static("1.0.0"));
    if let Some(t) = resp.headers().get(header::CONTENT_TYPE)
        && t.to_str().is_ok_and(|s| s.starts_with("application/json"))
    {
        out.insert(header::CONTENT_TYPE, t.clone());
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
    (status, out, body).into_response()
}

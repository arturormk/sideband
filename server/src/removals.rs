//! Deleting a post's attachment for good (D19): someone attached a document that must not
//! stay, such as one with sensitive information.
//!
//! Any participant may (D2), as with moving a post (D14): whoever notices it first should be
//! able to act, in an archived channel too. The file is deleted **permanently**, never into
//! the vault's `.trash/`. Its link is removed from the post's `attachments` and from the
//! `attachments` of the post's earlier versions (D17), so the vault no longer names it. The
//! post records who removed an attachment and when, not which one (`removed_attachments`:
//! `{by, at}`): the file's name may itself be what was sensitive.
//!
//! One `batch` is the commit point, under the channel's lock: the file deleted, the post and
//! its versions updated, at the revisions just read; all or nothing. Copies outside the
//! vault's current files (`.trash/` from before, backups, VaultDB's thumbnails) are removed
//! by an administrator with `sideband-purge`; browsers that showed it may have cached it.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Event, now};
use crate::names;
use crate::participants::Member;
use crate::posts::{attachments_dir, link_path};

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RemoveInput {
    /// The attachment's path, as the post lists it.
    pub path: String,
}

/// Is `path` a file in post `id`'s own attachment folder: `Attachments/<YYYY-MM>/<id>/`
/// (D18), or `Channels/<ch>/Documents/<id>/` (before D18, not refiled)? Only those are
/// deleted: a post edited outside Sideband could list any file of the vault.
pub(crate) fn own_file(id: &str, path: &str) -> bool {
    if !names::safe_vault_path(path) {
        return false;
    }
    let Some((dir, _)) = path.rsplit_once('/') else {
        return false;
    };
    if dir == attachments_dir(id) {
        return true;
    }
    matches!(dir.split('/').collect::<Vec<_>>().as_slice(),
             ["Channels", _, "Documents", d] if *d == id)
}

/// The `attachments` of a post or version without `path`, or None if it doesn't list it.
fn without(p: &Value, path: &str) -> Option<Vec<Value>> {
    let list = p["attachments"].as_array()?;
    let kept: Vec<Value> = list
        .iter()
        .filter(|v| link_path(v).as_deref() != Some(path))
        .cloned()
        .collect();
    (kept.len() < list.len()).then_some(kept)
}

/// Set `attachments` to `kept`, or remove the property when nothing is left.
fn attachments_step(path: &str, revision: &str, kept: Vec<Value>, mut set: Value) -> Value {
    let mut step = json!({ "op": "update_properties", "path": path,
                           "expected_revision": revision });
    if kept.is_empty() {
        step["remove"] = json!(["attachments"]);
    } else {
        set["attachments"] = json!(kept);
    }
    if set.as_object().is_some_and(|o| !o.is_empty()) {
        step["set"] = set;
    }
    step
}

pub async fn remove(app: &App, m: &Member, id: &str, i: RemoveInput) -> ApiResult<Value> {
    let found = names::is_ulid(id)
        .then(|| app.st.post_by_id(id))
        .transpose()?
        .flatten()
        .ok_or_else(|| ApiError::not_found("no such post"))?;
    // Archived channels too: a sensitive file must be removable wherever it is.
    if !app.has_channel(&found.channel) {
        return Err(ApiError::not_found("no such channel"));
    }
    let path = i.path;
    if !own_file(id, &path) {
        return Err(ApiError::bad(
            "only a file in the post's own attachment folder can be deleted here",
        ));
    }
    app.allow(&m.handle, "remove", app.cfg.limits.posts_per_minute)?;

    let lock = app.channel_lock(&found.channel);
    let _guard = lock.lock().await;
    let e = app
        .st
        .post_by_id(id)?
        .filter(|e| e.channel == found.channel)
        .ok_or_else(|| ApiError::new(409, "moved", "the post was moved meanwhile; try again"))?;
    let note = crate::edits::read_post(app, &e.path, id).await?;
    let p = &note["properties"];
    let Some(kept) = without(p, &path) else {
        return Err(ApiError::not_found(
            "the post has no such attachment (removed already?)",
        ));
    };
    let revision = note["revision"].as_str().unwrap_or_default().to_string();
    let at = now();

    let mut removed: Vec<Value> = p["removed_attachments"]
        .as_array()
        .cloned()
        .unwrap_or_default();
    removed.push(json!({ "by": m.handle, "at": at }));
    let mut steps = vec![attachments_step(
        &e.path,
        &revision,
        kept,
        json!({ "removed_attachments": removed }),
    )];

    // Its earlier versions list it too, as the post did then.
    let version_paths: Vec<String> = p["versions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(link_path)
                .filter(|v| names::safe_vault_path(v))
                .collect()
        })
        .unwrap_or_default();
    let mut written = vec![e.path.clone()];
    for v in app.db.read_many(&version_paths).await? {
        let vp = v["properties"].clone();
        if vp["version_of"].as_str() != Some(id) {
            continue;
        }
        if let (Some(kept), Some(vpath), Some(vrev)) = (
            without(&vp, &path),
            v["path"].as_str(),
            v["revision"].as_str(),
        ) {
            steps.push(attachments_step(vpath, vrev, kept, json!({})));
            written.push(vpath.to_string());
        }
    }

    // The file, for good; unless it is gone already (deleted outside Sideband).
    let exists = app
        .db
        .query(
            "SELECT path FROM files WHERE path = :p",
            json!({ "p": path }),
        )
        .await?["rows"]
        .as_array()
        .is_some_and(|r| !r.is_empty());
    if exists {
        steps.push(json!({ "op": "delete_note", "path": path, "permanent": true }));
        written.push(path.clone());
    }

    for w in &written {
        app.st.write_in_flight(w, &now())?;
    }
    let res = match app.db.write("batch", json!({ "steps": steps })).await {
        Ok(v) => v,
        Err(err) if err.definitely_not_applied() => {
            for w in &written {
                app.st.write_abandoned(w)?;
            }
            tracing::warn!(
                "removing an attachment of {}: nothing written: {err}",
                e.path
            );
            if matches!(err, crate::vaultdb::Error::Api { status: 409, .. }) {
                return Err(ApiError::new(
                    409,
                    "changed",
                    "the post changed meanwhile; nothing was deleted, try again",
                ));
            }
            return Err(err.into());
        }
        Err(err) => {
            // Unknown outcome: the in-flight writes are settled at startup (`reconcile`).
            tracing::warn!(
                "removing an attachment of {}: outcome unknown: {err}",
                e.path
            );
            return Err(err.into());
        }
    };
    let mut post_rev = String::new();
    for f in res["files"].as_array().into_iter().flatten() {
        let Some(fp) = f["path"].as_str() else {
            continue;
        };
        // A deletion is recognised by the follower as "deleted" (`follow::handle`).
        let rev = f["revision"].as_str().unwrap_or("deleted");
        app.st.write_done(fp, rev)?;
        if fp == e.path {
            post_rev = rev.to_string();
        }
    }
    app.st.set_revision(&e.channel, e.seq, &post_rev)?;
    app.st.forget_file(&path)?;
    app.files.write().unwrap().remove(&path);
    if let Some(w) = res["warning"].as_str() {
        tracing::warn!("removing an attachment of {}: {w}", e.path);
    }

    // Its folder, once empty, goes too.
    if let Some((dir, _)) = path.rsplit_once('/') {
        drop_if_empty(app, dir).await;
    }

    crate::documents::refresh(app, id).await;
    app.emit(Event::AttachmentRemoved {
        channel: e.channel.clone(),
        seq: e.seq,
        id: id.into(),
        by: m.handle.clone(),
    });
    // The log names the post, not the file: an administrator purges copies by post id.
    tracing::info!(
        "{} deleted an attachment of post {id} ({} seq {}) for good{}",
        m.handle,
        e.channel,
        e.seq,
        if exists {
            ""
        } else {
            " (the file was gone already)"
        }
    );
    crate::posts::get(app, id).await
}

/// A folder Sideband emptied goes to `.trash/`, empty (a folder can't be deleted for good);
/// one that still holds files stays.
pub(crate) async fn drop_if_empty(app: &App, dir: &str) {
    let left = app
        .db
        .query(
            "SELECT path FROM files WHERE path >= :lo AND path < :hi LIMIT 1",
            json!({ "lo": format!("{dir}/"), "hi": format!("{dir}0") }),
        )
        .await
        .ok()
        .and_then(|r| r["rows"].as_array().map(|a| a.is_empty()));
    if left == Some(true)
        && let Err(err) = app.db.write("delete_note", json!({ "path": dir })).await
    {
        tracing::info!("{dir}/ is empty but stays: {err}");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_posts_own_files() {
        let id = ulid::Ulid::from_datetime(
            chrono::DateTime::parse_from_rfc3339("2026-11-03T10:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc)
                .into(),
        )
        .to_string();
        let other = ulid::Ulid::new().to_string();
        assert!(own_file(&id, &format!("Attachments/2026-11/{id}/scan.pdf")));
        assert!(own_file(
            &id,
            &format!("Channels/general/Documents/{id}/scan.pdf")
        ));
        assert!(!own_file(
            &id,
            &format!("Attachments/2026-12/{id}/scan.pdf")
        ));
        assert!(!own_file(
            &id,
            &format!("Attachments/2026-11/{other}/scan.pdf")
        ));
        assert!(!own_file(
            &id,
            &format!("Attachments/2026-11/{id}/sub/scan.pdf")
        ));
        assert!(!own_file(
            &id,
            &format!("Attachments/2026-11/{id}/../x.pdf")
        ));
        assert!(!own_file(&id, "Participants/ana.md"));
    }

    #[test]
    fn attachments_without_one() {
        let p = json!({ "attachments": ["[[A/1/x.png]]", "[[A/1/y.pdf]]"] });
        assert_eq!(without(&p, "A/1/x.png"), Some(vec![json!("[[A/1/y.pdf]]")]));
        assert_eq!(without(&p, "A/1/z.png"), None);
        assert_eq!(without(&json!({}), "A/1/x.png"), None);
        let step = attachments_step("p.md", "r", vec![], json!({}));
        assert_eq!(step["remove"], json!(["attachments"]));
        assert!(step.get("set").is_none());
    }
}

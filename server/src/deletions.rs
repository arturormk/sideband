//! Deleting a post (D20). Its author may, and an administrator (D36), in two ways:
//!
//! - **Keeping its history**: the post's file as it was is kept, byte for byte, as its next
//!   earlier version (as an edit keeps it, D17), with its attachments. Anyone can still read
//!   what it said; the stream no longer shows it.
//! - **For good** (sensitive information, for instance): its text, and everything in its own
//!   version and attachment folders (linked from it or not), are deleted permanently, never into the vault's `.trash/` (as D19 does for
//!   one attachment). Nothing the vault holds says any more what it said.
//!
//! Either way the post's place stays: its file is replaced by a short note in the same place,
//! still `type: sideband-post` with its id, channel, seq, author, publication time and
//! `reply_to`, plus `deleted` (and `erased` when deleted for good). So the channel's seqs stay
//! gapless (D8), replies still find what they answered, and links to the post reach the note.
//! A post deleted keeping its history may later be deleted for good. When an administrator
//! deleted someone else's post, the note says who, as `deleted_by`.
//!
//! One `batch` is the commit point, under the channel's lock: the copy or the deletions, and
//! the post rewritten at the revision just read; all or nothing. Copies outside the vault's
//! current files (`.trash/` from before, backups, VaultDB's thumbnails and index) are removed
//! by an administrator with `sideband-purge`.

use serde::Deserialize;
use serde_json::{Map, Value, json};

use crate::app::{ApiError, ApiResult, App, Event, now};
use crate::edits::{next_version, read_post, version_steps, versions_dir};
use crate::names;
use crate::participants::Member;
use crate::posts::attachments_dir;
use crate::removals::{drop_if_empty, own_file};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum History {
    /// Its text is kept as an earlier version.
    Keep,
    /// Its text, earlier versions and attachments are deleted for good.
    Erase,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteInput {
    pub history: History,
}

/// What a deleted post keeps, in this order: where it is, who wrote it when, what it replied
/// to, how it got here (D14), who deleted its attachments (D19), and which document versions
/// it published (D22). Never what it said.
const KEPT: [&str; 12] = [
    "id",
    "channel",
    "seq",
    "author",
    "published",
    "reply_to",
    "moved_from",
    "moved_from_seq",
    "moved_by",
    "moved",
    "removed_attachments",
    // Which document versions it published (D22): paths only, so chains reach past it.
    "replaces",
];

/// Is `path` one of post `id`'s own earlier versions: `Versions/<YYYY-MM>/<id>/` (D18), or
/// `Channels/<ch>/Versions/<id>/` (before D18, not refiled)?
fn own_version(id: &str, path: &str) -> bool {
    if !names::safe_vault_path(path) {
        return false;
    }
    let Some((dir, _)) = path.rsplit_once('/') else {
        return false;
    };
    dir == versions_dir(id)
        || matches!(dir.split('/').collect::<Vec<_>>().as_slice(),
                    ["Channels", _, "Versions", d] if *d == id)
}

/// Every file in post `id`'s own attachment and version folders, by month (D18) or under any
/// channel (before D18), whatever links to them.
async fn own_files(app: &App, id: &str) -> ApiResult<Vec<String>> {
    let (a, v) = (attachments_dir(id), versions_dir(id));
    let rows = app
        .db
        .query_all(
            "SELECT path FROM files
             WHERE ((path >= :a AND path < :a_end) OR (path >= :v AND path < :v_end)
                    OR path LIKE :old_a OR path LIKE :old_v)
               AND path > :after ORDER BY path",
            json!({ "a": format!("{a}/"), "a_end": format!("{a}0"),
                    "v": format!("{v}/"), "v_end": format!("{v}0"),
                    // A ULID has no LIKE wildcards.
                    "old_a": format!("Channels/%/Documents/{id}/%"),
                    "old_v": format!("Channels/%/Versions/{id}/%") }),
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| r[0].as_str())
        .filter(|f| own_file(id, f) || own_version(id, f))
        .map(String::from)
        .collect())
}

/// The deleted post's frontmatter: what it keeps of `p`, then the deletion. `by`: the
/// administrator who deleted it (D36); None for its author.
fn tombstone(
    p: &Value,
    deleted: &Value,
    erased: Option<&str>,
    by: Option<&str>,
    keep: &[(&str, Value)],
) -> Value {
    let mut set = Map::new();
    for k in KEPT {
        if !p[k].is_null() {
            set.insert(k.into(), p[k].clone());
        }
    }
    set.insert("deleted".into(), deleted.clone());
    if let Some(at) = erased {
        set.insert("erased".into(), json!(at));
    }
    if let Some(by) = by {
        set.insert("deleted_by".into(), json!(by));
    }
    for (k, v) in keep {
        set.insert((*k).into(), v.clone());
    }
    Value::Object(set)
}

pub async fn delete(app: &App, m: &Member, id: &str, i: DeleteInput) -> ApiResult<Value> {
    let found = names::is_ulid(id)
        .then(|| app.st.post_by_id(id))
        .transpose()?
        .flatten()
        .ok_or_else(|| ApiError::not_found("no such post"))?;
    // Archived channels too: what must not stay must go wherever it is.
    if !app.has_channel(&found.channel) {
        return Err(ApiError::not_found("no such channel"));
    }
    app.allow(&m.handle, "delete", app.cfg.limits.posts_per_minute)?;

    let lock = app.channel_lock(&found.channel);
    let _guard = lock.lock().await;
    let e = app
        .st
        .post_by_id(id)?
        .filter(|e| e.channel == found.channel)
        .ok_or_else(|| ApiError::new(409, "moved", "the post was moved meanwhile; try again"))?;
    let note = read_post(app, &e.path, id).await?;
    let p = &note["properties"];
    let own = p["author"].as_str() == Some(m.handle.as_str());
    if !own && !app.cfg.is_admin(&m.caller) {
        return Err(ApiError::new(
            403,
            "not_author",
            "only its author or an administrator can delete a post",
        ));
    }
    let by = (!own).then_some(m.handle.as_str());
    let who = if own {
        "its author"
    } else {
        "an administrator"
    };
    let already = !p["deleted"].is_null();
    if !p["erased"].is_null() || (already && i.history == History::Keep) {
        return Err(ApiError::new(409, "deleted", "the post is deleted already"));
    }
    let revision = note["revision"].as_str().unwrap_or_default().to_string();
    let content = note["content"].as_str().unwrap_or_default();
    let at = now();
    // A post deleted earlier, now deleted for good, keeps when it was deleted.
    let deleted = if already {
        p["deleted"].clone()
    } else {
        json!(at)
    };

    let mut steps: Vec<Value> = vec![];
    let mut written: Vec<String> = vec![];
    let mut gone: Vec<String> = vec![];
    let (set, body) = match i.history {
        History::Keep => {
            let (vpath, n) = next_version(app, p, id);
            steps.extend(version_steps(&vpath, content, id, n, &at));
            written.push(vpath.clone());
            let mut versions = p["versions"].as_array().cloned().unwrap_or_default();
            versions.push(json!(format!("[[{vpath}]]")));
            // Its attachments stay where they were, still linked: D19 can delete them.
            let mut keep = vec![];
            if p["attachments"].as_array().is_some_and(|a| !a.is_empty()) {
                keep.push(("attachments", p["attachments"].clone()));
            }
            keep.push(("versions", json!(versions)));
            (
                tombstone(p, &deleted, None, by, &keep),
                format!("Deleted by {who}. What it said is kept in its earlier versions.\n"),
            )
        }
        History::Erase => {
            // Everything in the post's own folders, for good: its earlier versions and
            // attachments, listed by the post or not (a link removed in Obsidian, say).
            for f in own_files(app, id).await? {
                steps.push(json!({ "op": "delete_note", "path": f, "permanent": true }));
                gone.push(f);
            }
            (
                tombstone(p, &deleted, Some(&at), by, &[]),
                format!("Deleted for good by {who}.\n"),
            )
        }
    };
    // The post's place: a short note, then what it keeps, in order.
    steps.push(
        json!({ "op": "replace_note", "path": e.path, "expected_revision": revision,
                       "content": format!("---\ntype: sideband-post\n---\n{body}") }),
    );
    steps.push(json!({ "op": "update_properties", "path": e.path, "set": set }));
    written.push(e.path.clone());
    written.extend(gone.iter().cloned());

    for w in &written {
        app.st.write_in_flight(w, &now())?;
    }
    let res = match app.db.write("batch", json!({ "steps": steps })).await {
        Ok(v) => v,
        Err(err) if err.definitely_not_applied() => {
            for w in &written {
                app.st.write_abandoned(w)?;
            }
            tracing::warn!("deleting {}: nothing written: {err}", e.path);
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
            tracing::warn!("deleting {}: outcome unknown: {err}", e.path);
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
    if let Some(w) = res["warning"].as_str() {
        tracing::warn!("deleting {}: {w}", e.path);
    }
    {
        let mut files = app.files.write().unwrap();
        for g in &gone {
            files.remove(g);
        }
        if let [vpath, ..] = written.as_slice()
            && i.history == History::Keep
        {
            files.insert(vpath.clone());
        }
    }
    for g in &gone {
        app.st.forget_file(g)?;
    }
    // What the post said, parsed, leaves the cache too.
    app.post_cache
        .lock()
        .unwrap()
        .retain(|k, _| !k.starts_with(&format!("{}@", e.path)));

    // Emptied folders go too.
    if i.history == History::Erase {
        let mut dirs: Vec<&str> = gone
            .iter()
            .filter_map(|g| g.rsplit_once('/').map(|(d, _)| d))
            .collect();
        dirs.sort();
        dirs.dedup();
        for d in dirs {
            drop_if_empty(app, d).await;
        }
    }

    crate::documents::refresh(app, id).await;
    app.emit(Event::Deleted {
        channel: e.channel.clone(),
        seq: e.seq,
        id: id.into(),
        author: p["author"].as_str().unwrap_or_default().into(),
        by: m.handle.clone(),
    });
    // The log names the post, not what it said: an administrator purges copies by post id.
    tracing::info!(
        "{}{} deleted post {id} ({} seq {}){}",
        m.handle,
        if own { "" } else { " (administrator)" },
        e.channel,
        e.seq,
        match i.history {
            History::Keep => ", keeping its history".to_string(),
            History::Erase => format!(" for good, with {} file(s)", gone.len()),
        }
    );
    crate::posts::get(app, id).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_posts_own_versions() {
        let id = ulid::Ulid::from_datetime(
            chrono::DateTime::parse_from_rfc3339("2026-11-03T10:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc)
                .into(),
        )
        .to_string();
        let other = ulid::Ulid::new().to_string();
        assert!(own_version(&id, &format!("Versions/2026-11/{id}/v1.md")));
        assert!(own_version(
            &id,
            &format!("Channels/general/Versions/{id}/v2.md")
        ));
        assert!(!own_version(
            &id,
            &format!("Versions/2026-11/{other}/v1.md")
        ));
        assert!(!own_version(&id, &format!("Versions/2026-11/{id}/x/v1.md")));
        assert!(!own_version(&id, "Participants/ana.md"));
    }

    #[test]
    fn a_deleted_post_keeps_where_and_who_not_what() {
        let p = json!({ "type": "sideband-post", "id": "X", "channel": "general", "seq": 4,
                        "author": "ana", "published": "2026-12-18T10:00:00Z",
                        "summary": "secret", "tags": ["a"], "reply_to": "Y",
                        "attachments": ["[[A/x.pdf]]"], "custom": "secret too" });
        let t = tombstone(&p, &json!("now"), Some("now"), None, &[]);
        let keys: Vec<&str> = t.as_object().unwrap().keys().map(|k| k.as_str()).collect();
        assert_eq!(
            keys,
            [
                "id",
                "channel",
                "seq",
                "author",
                "published",
                "reply_to",
                "deleted",
                "erased"
            ]
        );
    }
}

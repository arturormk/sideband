//! Editing a published post (D17). Only its author may, and only its text: body, summary,
//! rationale, tags and mentions. Attachments, `reply_to` and where it is filed stay.
//!
//! Posts are history (C16), so nothing an edit replaces is lost: the post's file as it was is
//! kept, byte for byte, as `Versions/<YYYY-MM>/<id>/v<n>.md` (`type:
//! sideband-post-version`, `version_of`, `version`, `superseded`; the month the post was made,
//! outside any channel so that nothing moves with the post, D18), and the post links its
//! earlier versions in `versions`, by full path. The post keeps its id, seq and path; `edited` says when.
//!
//! One `batch` is the commit point: the copy, and the post rewritten at the revision its author
//! saw (its frontmatter as on disk, the new body, then the changed properties). A post changed
//! meanwhile, in Sideband or outside it, fails the edit with the current post.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Event, now};
use crate::names;
use crate::participants::Member;
use crate::posts::{check_tags_and_mentions, check_text, link_path, opt_text};

/// An earlier version of a post.
pub const VERSION: &str = "sideband-post-version";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EditInput {
    /// The post's revision as its author last saw it.
    pub revision: String,
    #[serde(default)]
    pub body: String,
    /// Absent or empty: removed.
    pub rationale: Option<String>,
    pub summary: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub mentions: Vec<String>,
}

/// Where a post's earlier versions go, whatever channel it is in (D18):
/// `Versions/<YYYY-MM>/<id>`, the month the post was made.
pub fn versions_dir(id: &str) -> String {
    format!("Versions/{}/{id}", crate::posts::month_of(id))
}

/// Where the post's next earlier version goes, and its number: the next one not taken.
pub(crate) fn next_version(app: &App, p: &Value, id: &str) -> (String, usize) {
    let dir = versions_dir(id);
    let mut n = p["versions"].as_array().map_or(0, |v| v.len()) + 1;
    let files = app.files.read().unwrap();
    while files.contains(&format!("{dir}/v{n}.md")) {
        n += 1;
    }
    (format!("{dir}/v{n}.md"), n)
}

/// The batch steps that keep a post's file (`content`, frontmatter and all), byte for byte,
/// as its earlier version `n`, superseded at `superseded`.
pub(crate) fn version_steps(
    path: &str,
    content: &str,
    id: &str,
    n: usize,
    superseded: &str,
) -> [Value; 2] {
    [
        json!({ "op": "create_note", "path": path, "body": content }),
        json!({ "op": "update_properties", "path": path, "set": {
            "type": VERSION, "version_of": id, "version": n, "superseded": superseded } }),
    ]
}

/// The post's file as it is now, refusing anything that isn't post `id`.
pub(crate) async fn read_post(app: &App, path: &str, id: &str) -> ApiResult<Value> {
    let mut n = match app
        .db
        .call("read_note", json!({ "path": path, "part": "all" }))
        .await
    {
        Ok(n) => n,
        Err(e) if e.kind() == "not_found" => {
            return Err(ApiError::new(409, "changed", format!("{path} is missing")));
        }
        Err(e) => return Err(e.into()),
    };
    // The body: everything from `body_line` on (`part: "all"` gives the whole file).
    let body_line = n["body_line"].as_u64().unwrap_or(1).max(1) as usize;
    let body: String = n["content"]
        .as_str()
        .unwrap_or_default()
        .split_inclusive('\n')
        .skip(body_line - 1)
        .collect();
    n["body"] = json!(body);
    let p = &n["properties"];
    if p["type"].as_str() == Some(crate::moves::MOVED) {
        return Err(ApiError::new(
            409,
            "moved",
            "the post was moved; edit it where it is now",
        ));
    }
    if p["type"].as_str() != Some("sideband-post") || p["id"].as_str() != Some(id) {
        return Err(ApiError::new(
            409,
            "changed",
            format!("{path} was changed outside Sideband; not edited"),
        ));
    }
    Ok(n)
}

fn list(p: &Value, k: &str) -> Vec<String> {
    p[k].as_array()
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default()
}

pub async fn edit(app: &App, m: &Member, id: &str, i: EditInput) -> ApiResult<Value> {
    let found = names::is_ulid(id)
        .then(|| app.st.post_by_id(id))
        .transpose()?
        .flatten()
        .ok_or_else(|| ApiError::not_found("no such post"))?;
    app.open_channel(&found.channel)?;
    let rationale = opt_text(&i.rationale);
    let summary = opt_text(&i.summary);
    check_text(app, &i.body, &rationale, &summary)?;
    let (tags, mentions) = check_tags_and_mentions(app, &i.tags, &i.mentions)?;

    let lock = app.channel_lock(&found.channel);
    let _guard = lock.lock().await;
    let e = app
        .st
        .post_by_id(id)?
        .filter(|e| e.channel == found.channel)
        .ok_or_else(|| ApiError::new(409, "moved", "the post was moved meanwhile; try again"))?;
    let note = read_post(app, &e.path, id).await?;
    let p = &note["properties"];
    if p["author"].as_str() != Some(m.handle.as_str()) {
        return Err(ApiError::new(
            403,
            "not_author",
            "only its author can edit a post; reply to it instead",
        ));
    }
    if !p["deleted"].is_null() {
        return Err(ApiError::new(
            409,
            "deleted",
            "the post was deleted by its author",
        ));
    }
    let revision = note["revision"].as_str().unwrap_or_default().to_string();
    if revision != i.revision {
        return Err(ApiError::new(
            409,
            "changed",
            "the post changed since you opened it; nothing was saved",
        )
        .with(json!({ "current": crate::posts::post_json(app, &e, &note) })));
    }
    let has_attachments = p["attachments"].as_array().is_some_and(|a| !a.is_empty());
    if i.body.trim().is_empty() && summary.is_none() && !has_attachments {
        return Err(ApiError::bad(
            "a post needs a body, a summary or an attachment",
        ));
    }

    // Nothing changed: nothing to write, no version to keep.
    let mut body = i.body;
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    let same = note["body"].as_str() == Some(body.as_str())
        && p["rationale"].as_str().map(str::to_string) == rationale
        && p["summary"].as_str().map(str::to_string) == summary
        && list(p, "tags") == tags
        && list(p, "mentions") == mentions;
    if same {
        return crate::posts::get(app, id).await;
    }
    app.allow(&m.handle, "edit", app.cfg.limits.posts_per_minute)?;

    let mut versions: Vec<Value> = p["versions"].as_array().cloned().unwrap_or_default();
    let (version_path, n) = next_version(app, p, id);
    let edited = now();

    // The post's frontmatter exactly as on disk, then the new body.
    let content = note["content"].as_str().unwrap_or_default();
    let body_line = note["body_line"].as_u64().unwrap_or(1).max(1) as usize;
    let mut new: String = content.split_inclusive('\n').take(body_line - 1).collect();
    if !new.is_empty() && !new.ends_with('\n') {
        new.push('\n');
    }
    new.push_str(&body);

    versions.push(json!(format!("[[{version_path}]]")));
    let mut set = json!({ "edited": edited, "versions": versions });
    let mut remove: Vec<&str> = vec![];
    for (k, v) in [("rationale", &rationale), ("summary", &summary)] {
        match v {
            Some(v) => set[k] = json!(v),
            None if !p[k].is_null() => remove.push(k),
            None => {}
        }
    }
    for (k, v) in [("mentions", &mentions), ("tags", &tags)] {
        if !v.is_empty() {
            set[k] = json!(v);
        } else if !p[k].is_null() {
            remove.push(k);
        }
    }
    let mut post_props = json!({ "op": "update_properties", "path": e.path, "set": set });
    if !remove.is_empty() {
        post_props["remove"] = json!(remove);
    }
    let [copy, mark] = version_steps(&version_path, content, id, n, &edited);
    let steps = json!([
        copy,
        mark,
        { "op": "replace_note", "path": e.path, "expected_revision": revision, "content": new },
        post_props,
    ]);

    let paths = [version_path.as_str(), e.path.as_str()];
    for p in paths {
        app.st.write_in_flight(p, &now())?;
    }
    let res = match app.db.write("batch", json!({ "steps": steps })).await {
        Ok(v) => v,
        Err(err) if err.definitely_not_applied() => {
            for p in paths {
                app.st.write_abandoned(p)?;
            }
            tracing::warn!("edit of {}: nothing written: {err}", e.path);
            if matches!(err, crate::vaultdb::Error::Api { status: 409, .. }) {
                return Err(ApiError::new(
                    409,
                    "changed",
                    "the post changed since you opened it; nothing was saved",
                ));
            }
            return Err(err.into());
        }
        Err(err) => {
            // Unknown outcome: the in-flight writes are settled at startup (`reconcile`);
            // until then the post is read from the vault as it is.
            tracing::warn!("edit of {}: outcome unknown: {err}", e.path);
            return Err(err.into());
        }
    };
    let rev_of = |path: &str| {
        res["files"]
            .as_array()
            .and_then(|fs| fs.iter().find(|f| f["path"].as_str() == Some(path)))
            .and_then(|f| f["revision"].as_str())
            .unwrap_or("")
            .to_string()
    };
    let post_rev = rev_of(&e.path);
    app.st.write_done(&version_path, &rev_of(&version_path))?;
    app.st.write_done(&e.path, &post_rev)?;
    app.st.set_revision(&e.channel, e.seq, &post_rev)?;
    if let Some(w) = res["warning"].as_str() {
        tracing::warn!("edit of {}: {w}", e.path);
    }
    app.files.write().unwrap().insert(version_path.clone());
    crate::documents::refresh(app, id).await;
    app.emit(Event::Edited {
        channel: e.channel.clone(),
        seq: e.seq,
        id: id.into(),
        author: m.handle.clone(),
    });
    tracing::info!(
        "{} edited {} seq {}; the earlier text is {version_path}",
        m.handle,
        e.channel,
        e.seq
    );
    crate::posts::get(app, id).await
}

/// A post's earlier versions, oldest first, each rendered, with when it was written and when
/// it was superseded.
pub async fn versions(app: &App, id: &str) -> ApiResult<Value> {
    let e = names::is_ulid(id)
        .then(|| app.st.post_by_id(id))
        .transpose()?
        .flatten()
        .ok_or_else(|| ApiError::not_found("no such post"))?;
    let Some(note) = app.db.read_note(&e.path).await? else {
        return Err(ApiError::not_found("no such post"));
    };
    let paths: Vec<String> = note["properties"]["versions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(link_path)
                .filter(|p| names::safe_vault_path(p))
                .collect()
        })
        .unwrap_or_default();
    let notes = app.db.read_many(&paths).await?;
    // Links in a version are relative to where the post is.
    let dir = e.path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let mut out = vec![];
    for path in &paths {
        let Some(n) = notes.iter().find(|n| n["path"].as_str() == Some(path)) else {
            out.push(json!({ "path": path, "missing": true }));
            continue;
        };
        let p = &n["properties"];
        if p["version_of"].as_str() != Some(id) {
            out.push(json!({ "path": path, "missing": true }));
            continue;
        }
        let body = n["body"].as_str().unwrap_or("");
        out.push(json!({
            "path": path,
            "version": p["version"],
            // When this text was written: published, or the edit that made it.
            "written": p["edited"].as_str().or(p["published"].as_str()),
            "superseded": p["superseded"],
            "rationale": p["rationale"],
            "summary": p["summary"],
            "tags": p["tags"].as_array().cloned().unwrap_or_default(),
            "body": body,
            "html": app.render(body, dir),
        }));
    }
    Ok(json!({ "id": id, "versions": out }))
}

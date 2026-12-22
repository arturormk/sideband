//! Publishing and reading posts (PLAN.md §2.1, D8, D10).
//!
//! draft → binary attachments (tus or PUT, never replacing) → publish: channel lock →
//! settle any pending seq → allocate the next seq (pending) → one `batch` of `create_note`
//! (Markdown documents + the post) = the commit point → mark published → notify.
//! "Since N" and history come from Sideband's sequence log, never from polling VaultDB.

use std::collections::HashSet;
use std::sync::Arc;

use anyhow::{Context, bail};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Event, now};
use crate::names;
use crate::participants::Member;
use crate::render::encode_path;
use crate::state::{DraftFile, LogEntry, Pending};

pub fn channel_dir(channel: &str) -> String {
    format!("Channels/{channel}")
}

/// The month a post or draft id (a ULID) was made in, `YYYY-MM`: the folder its attachments and
/// earlier versions are filed under (D18). Ids that aren't ULIDs get the current month.
pub fn month_of(id: &str) -> String {
    let t = ulid::Ulid::from_string(id)
        .map(|u| chrono::DateTime::<chrono::Utc>::from(u.datetime()))
        .unwrap_or_else(|_| chrono::Utc::now());
    t.format("%Y-%m").to_string()
}

/// Where a post's attachments go, whatever channel it is or will be in (D18):
/// `Attachments/<YYYY-MM>/<id>`.
pub fn attachments_dir(id: &str) -> String {
    format!("Attachments/{}/{id}", month_of(id))
}

#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PostInput {
    /// A draft holding uploaded files; its id becomes the post's.
    pub draft: Option<String>,
    pub rationale: Option<String>,
    pub summary: Option<String>,
    #[serde(default)]
    pub body: String,
    pub reply_to: Option<String>,
    #[serde(default)]
    pub tags: Vec<String>,
    #[serde(default)]
    pub mentions: Vec<String>,
    /// Markdown documents, written in the post's batch (D8).
    #[serde(default)]
    pub documents: Vec<DocumentInput>,
    /// New versions of documents (D22): which of the post's attachments replaces which
    /// version.
    #[serde(default)]
    pub replaces: Vec<crate::documents::ReplaceInput>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DocumentInput {
    pub name: String,
    pub content: String,
}

pub(crate) fn opt_text(v: &Option<String>) -> Option<String> {
    v.as_ref()
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
}

/// A new draft: an id for the post-to-be, so files can be uploaded before it is published.
pub fn new_draft(app: &App, m: &Member, channel: &str) -> ApiResult<Value> {
    app.open_channel(channel)?;
    let id = ulid::Ulid::new().to_string();
    let created = now();
    app.st.new_draft(&id, channel, &m.handle, &created)?;
    Ok(json!({ "id": id, "channel": channel, "created": created,
               "expires_hours": app.cfg.limits.draft_hours }))
}

/// The caller's open draft, or an error saying why not.
pub fn own_draft(app: &App, m: &Member, id: &str) -> ApiResult<crate::state::Draft> {
    if !names::is_ulid(id) {
        return Err(ApiError::not_found("no such draft"));
    }
    let d = app
        .st
        .draft(id)?
        .filter(|d| d.author == m.handle)
        .ok_or_else(|| ApiError::not_found("no such draft"))?;
    if d.status != "open" {
        return Err(ApiError::new(
            409,
            "draft_closed",
            format!("the draft is {}", d.status),
        ));
    }
    Ok(d)
}

/// The files of a draft, settling uploads that finished while Sideband wasn't looking.
pub async fn draft_files(app: &App, draft: &str) -> ApiResult<(Vec<DraftFile>, Vec<String>)> {
    let mut files = app.st.draft_files(draft)?;
    let mut uploading = vec![];
    for u in app.st.draft_uploads(draft)? {
        if u.status != "open" || files.iter().any(|f| f.path == u.path) {
            continue;
        }
        match app.db.read_note(&u.path).await? {
            Some(n) => {
                let rev = n["revision"].as_str().unwrap_or_default().to_string();
                crate::uploads::committed(app, &u, &rev)?;
                files = app.st.draft_files(draft)?;
            }
            None => uploading.push(u.name.clone()),
        }
    }
    Ok((files, uploading))
}

/// The limits on a post's text, for publishing and editing.
pub(crate) fn check_text(
    app: &App,
    body: &str,
    rationale: &Option<String>,
    summary: &Option<String>,
) -> ApiResult<()> {
    if body.len() > app.cfg.limits.max_body_bytes {
        return Err(ApiError::new(413, "too_large", "the body is too long"));
    }
    if rationale.as_ref().is_some_and(|r| r.chars().count() > 2000)
        || summary.as_ref().is_some_and(|s| s.chars().count() > 4000)
    {
        return Err(ApiError::bad(
            "rationale (2,000) or summary (4,000 characters) too long",
        ));
    }
    Ok(())
}

/// Tags without `#` and mentions without `@`, checked and without repeats (a tag repeated
/// in another case is a repeat; the first spelling stays).
pub(crate) fn check_tags_and_mentions(
    app: &App,
    tags_in: &[String],
    mentions_in: &[String],
) -> ApiResult<(Vec<String>, Vec<String>)> {
    let mut tags = vec![];
    for t in tags_in {
        let t = t.trim().trim_start_matches('#');
        names::check_tag(t).map_err(|e| ApiError::bad(e.to_string()))?;
        if !tags.iter().any(|x: &String| names::same_tag(x, t)) {
            tags.push(t.to_string());
        }
    }
    let mut mentions = vec![];
    let people = app.people.read().unwrap();
    for h in mentions_in {
        let h = h.trim().trim_start_matches('@');
        if people.by_handle(h).is_none() {
            return Err(ApiError::bad(format!("no participant {h:?} to mention")));
        }
        if !mentions.iter().any(|x: &String| x == h) {
            mentions.push(h.to_string());
        }
    }
    Ok((tags, mentions))
}

pub async fn publish(app: &App, m: &Member, channel: &str, input: PostInput) -> ApiResult<Value> {
    app.open_channel(channel)?;
    let lim = &app.cfg.limits;
    let rationale = opt_text(&input.rationale);
    let summary = opt_text(&input.summary);
    let empty = input.body.trim().is_empty() && summary.is_none() && input.documents.is_empty();
    if empty && input.draft.is_none() {
        return Err(ApiError::bad(
            "a post needs a body, a summary or an attachment",
        ));
    }
    check_text(app, &input.body, &rationale, &summary)?;
    let (tags, mentions) = check_tags_and_mentions(app, &input.tags, &input.mentions)?;
    if let Some(r) = &input.reply_to
        && app.st.post_by_id(r)?.is_none()
    {
        return Err(ApiError::bad("reply_to: no such post"));
    }
    if input.documents.len() > 20 {
        return Err(ApiError::bad("at most 20 documents per post"));
    }
    app.allow(&m.handle, "post", lim.posts_per_minute)?;

    // The post's id: the draft's, or a new one.
    let (id, mut files) = match &input.draft {
        Some(d) => {
            let draft = own_draft(app, m, d)?;
            if draft.channel != channel {
                return Err(ApiError::bad("the draft belongs to another channel"));
            }
            let (files, uploading) = draft_files(app, d).await?;
            if !uploading.is_empty() {
                return Err(ApiError::new(409, "uploading", "files are still uploading")
                    .with(json!({ "files": uploading })));
            }
            if empty && files.is_empty() {
                return Err(ApiError::bad(
                    "a post needs a body, a summary or an attachment",
                ));
            }
            (d.clone(), files)
        }
        None => {
            let id = ulid::Ulid::new().to_string();
            app.st.new_draft(&id, channel, &m.handle, &now())?;
            (id, vec![])
        }
    };
    let mut names_used: HashSet<String> = files.iter().map(|f| f.name.to_lowercase()).collect();
    for d in &input.documents {
        let name = names::file_name(&d.name).map_err(|e| ApiError::bad(e.to_string()))?;
        let name = if name.to_lowercase().ends_with(".md") {
            name
        } else {
            format!("{name}.md")
        };
        if !names_used.insert(name.to_lowercase()) {
            return Err(ApiError::bad(format!("two documents named {name}")));
        }
        if d.content.len() > lim.max_body_bytes {
            return Err(ApiError::new(
                413,
                "too_large",
                format!("{name} is too long"),
            ));
        }
        files.push(DraftFile {
            path: format!("{}/{name}", attachments_dir(&id)),
            name,
            kind: "markdown".into(),
            revision: None,
            content: Some(d.content.clone()),
        });
    }

    let fields = Fields {
        rationale,
        summary,
        body: input.body,
        reply_to: input.reply_to,
        tags,
        mentions,
        replaces: input.replaces,
    };
    let out = commit(app, channel, &id, &m.handle, &files, fields).await?;
    // Your own post is nothing new to you (D27). The post is published either way.
    if let Some(seq) = out["seq"].as_i64()
        && let Err(e) = app.st.read_own_post(&m.caller.user_id, channel, seq)
    {
        tracing::warn!("read mark after publish {channel} seq {seq}: {e:#}");
    }
    Ok(out)
}

struct Fields {
    rationale: Option<String>,
    summary: Option<String>,
    body: String,
    reply_to: Option<String>,
    tags: Vec<String>,
    mentions: Vec<String>,
    replaces: Vec<crate::documents::ReplaceInput>,
}

/// Steps 3–5 of PLAN.md §2.1, under the channel's lock.
async fn commit(
    app: &App,
    channel: &str,
    id: &str,
    author: &str,
    files: &[DraftFile],
    f: Fields,
) -> ApiResult<Value> {
    let lock = app.channel_lock(channel);
    let _guard = lock.lock().await;
    settle_channel(app, channel).await?;
    // New versions of documents: each must replace its document's current version (D22).
    let named: Vec<(String, String)> = files
        .iter()
        .map(|f| (f.name.clone(), f.path.clone()))
        .collect();
    let replaces = crate::documents::check_replaces(app, channel, &named, &f.replaces)?;

    let ts = chrono::Utc::now();
    let stamp = ts.format("%Y%m%dT%H%M%SZ").to_string();
    let month = ts.format("%Y-%m").to_string();
    let published = ts.format("%Y-%m-%dT%H:%M:%SZ").to_string();
    let (seq, path) = app.st.alloc_seq(channel, id, |seq| {
        format!(
            "{}/Posts/{month}/{stamp}-{seq:06}-{author}.md",
            channel_dir(channel)
        )
    })?;

    // Frontmatter for triage, in a deliberate order; the body is the long form (D10).
    let mut props = json!({
        "type": "sideband-post",
        "id": id,
        "channel": channel,
        "seq": seq,
        "author": author,
        "published": published,
    });
    if let Some(r) = &f.rationale {
        props["rationale"] = json!(r);
    }
    if let Some(s) = &f.summary {
        props["summary"] = json!(s);
    }
    if let Some(r) = &f.reply_to {
        props["reply_to"] = json!(r);
    }
    if !f.mentions.is_empty() {
        props["mentions"] = json!(f.mentions);
    }
    if !f.tags.is_empty() {
        props["tags"] = json!(f.tags);
    }
    if !files.is_empty() {
        props["attachments"] = json!(
            files
                .iter()
                .map(|f| format!("[[{}]]", f.path))
                .collect::<Vec<_>>()
        );
    }
    if !replaces.is_empty() {
        props["replaces"] = json!(
            replaces
                .iter()
                .map(|(f, p)| json!({ "file": format!("[[{f}]]"), "previous": format!("[[{p}]]") }))
                .collect::<Vec<_>>()
        );
    }
    let mut steps: Vec<Value> = files
        .iter()
        .filter(|f| f.kind == "markdown")
        .map(|f| {
            let mut body = f.content.clone().unwrap_or_default();
            if !body.ends_with('\n') {
                body.push('\n');
            }
            json!({ "op": "create_note", "path": f.path, "body": body })
        })
        .collect();
    let mut body = f.body;
    if !body.is_empty() && !body.ends_with('\n') {
        body.push('\n');
    }
    steps.push(json!({ "op": "create_note", "path": path, "properties": props, "body": body }));
    let paths: Vec<String> = steps
        .iter()
        .map(|s| s["path"].as_str().unwrap().to_string())
        .collect();
    for p in &paths {
        app.st.write_in_flight(p, &now())?;
    }

    let res = match app.db.write("batch", json!({ "steps": steps })).await {
        Ok(v) => v,
        Err(e) if e.definitely_not_applied() => {
            // Nothing was written (C14): give the seq back; no gap.
            for p in &paths {
                app.st.write_abandoned(p)?;
            }
            app.st.release_seq(channel, seq)?;
            tracing::warn!("publish {channel}: nothing written, seq {seq} released: {e}");
            return Err(e.into());
        }
        Err(e) => {
            // Unknown outcome: left pending; settled from the vault before the next publish.
            tracing::warn!("publish {channel} seq {seq}: outcome unknown, left pending: {e}");
            return Err(e.into());
        }
    };
    let mut post_rev = None;
    for fr in res["files"]
        .as_array()
        .context("batch result without files")?
    {
        let (p, r) = (
            fr["path"].as_str().unwrap_or(""),
            fr["revision"].as_str().unwrap_or(""),
        );
        app.st.write_done(p, r)?;
        if p == path {
            post_rev = Some(r.to_string());
        }
    }
    let post_rev = post_rev.context("batch result lacks the post")?;
    app.st
        .mark_published(channel, seq, &post_rev, &published, Some(id))?;
    // Indexed before the lock is released, so the next replacement sees this version.
    app.docs.write().unwrap().set_post(id, &props);
    if let Some(w) = res["warning"].as_str() {
        tracing::warn!("publish {channel} seq {seq}: {w}");
    }
    {
        let mut idx = app.files.write().unwrap();
        for p in paths {
            idx.insert(p);
        }
    }
    app.emit(Event::Post {
        channel: channel.into(),
        seq,
        id: id.into(),
        author: author.into(),
    });
    // Here, not on the event: a moved post is a `post` event too, and nothing new (D35).
    if let Some(p) = &app.push {
        p.published(channel, seq, id);
    }
    tracing::info!("published {channel} seq {seq} by {author}");
    Ok(json!({ "id": id, "channel": channel, "seq": seq, "path": path, "published": published }))
}

/// An earlier publish or move into this channel had an unknown outcome: settle it first, or
/// refuse (VaultDB unreachable) without allocating, so seqs stay gapless. Call with the
/// channel's lock held.
pub(crate) async fn settle_channel(app: &App, channel: &str) -> anyhow::Result<()> {
    for p in app
        .st
        .pending()?
        .into_iter()
        .filter(|p| p.channel == channel)
        .rev()
    {
        let r = settle(app, &p)
            .await
            .context("an earlier post in this channel is unsettled")?;
        tracing::info!("settled before writing: {r}");
    }
    Ok(())
}

/// Settle one pending seq from what is on disk. A pending seq is always the last of its
/// channel when this runs (startup, or under the channel lock before allocating), so
/// releasing it leaves no gap.
async fn settle(app: &App, p: &Pending) -> anyhow::Result<String> {
    match app.db.read_note(&p.path).await? {
        Some(note) => {
            if note["properties"]["id"].as_str() != Some(p.id.as_str()) {
                bail!(
                    "{}: exists but is not post {}; refusing to guess",
                    p.path,
                    p.id
                );
            }
            let rev = note["revision"].as_str().unwrap_or("").to_string();
            app.st.write_done(&p.path, &rev)?;
            let at = note["properties"]["published"]
                .as_str()
                .unwrap_or("")
                .to_string();
            app.st
                .mark_published(&p.channel, p.seq, &rev, &at, Some(&p.id))?;
            // A move (one batch: all or nothing): its old places now hold their notes.
            for (ch, seq, path) in app.st.unsettled_moves(&p.id)? {
                let n = app.db.read_note(&path).await?;
                let rev = n
                    .as_ref()
                    .filter(|n| n["properties"]["type"].as_str() == Some(crate::moves::MOVED))
                    .and_then(|n| n["revision"].as_str())
                    .with_context(|| format!("{path}: the moved post's note isn't there"))?;
                app.st.write_done(&path, rev)?;
                app.st.finish_move(&ch, seq, rev)?;
            }
            Ok(format!(
                "{} seq {}: post on disk → published",
                p.channel, p.seq
            ))
        }
        None => {
            app.st.write_abandoned(&p.path)?;
            app.st.release_seq(&p.channel, p.seq)?;
            // A move that didn't happen: the post is still in its old place.
            for (ch, seq, path) in app.st.unsettled_moves(&p.id)? {
                app.st.write_abandoned(&path)?;
                app.st.undo_move(&ch, seq, &p.id)?;
            }
            Ok(format!(
                "{} seq {}: no post on disk → released (no gap)",
                p.channel, p.seq
            ))
        }
    }
}

/// Startup recovery (PLAN.md §2.1), before anything is served.
pub async fn reconcile(app: &App) -> anyhow::Result<Vec<String>> {
    let mut report = vec![];
    // Highest seq first: each is then the last of its channel when settled.
    let mut pending = app.st.pending()?;
    pending.sort_by(|a, b| (&a.channel, b.seq).cmp(&(&b.channel, a.seq)));
    for p in &pending {
        report.push(settle(app, p).await?);
    }
    // In-flight writes left by a crash: did they reach the disk?
    for path in app.st.in_flight_writes()? {
        if app.st.upload_path_open(&path)? {
            continue; // an upload still in progress; its commit records it
        }
        match app.db.read_note(&path).await? {
            Some(n) => {
                app.st
                    .write_done(&path, n["revision"].as_str().unwrap_or(""))?;
                report.push(format!("{path}: in-flight write found on disk → own"));
            }
            None => {
                app.st.write_abandoned(&path)?;
                report.push(format!("{path}: in-flight write not on disk → forgotten"));
            }
        }
    }
    Ok(report)
}

/// Bring the sequence log up to date with the posts in the vault (Sideband's state is not
/// knowledge: if it was lost, or posts arrived by sync, the vault decides).
pub async fn import_from_vault(app: &App) -> anyhow::Result<usize> {
    let rows = app
        .db
        .query_all(
            "SELECT path, channel, seq, id, published, revision, type, moved_post FROM documents
             WHERE type IN ('sideband-post', :moved) AND path > :after ORDER BY path",
            json!({ "moved": crate::moves::MOVED }),
        )
        .await?;
    let mut n = 0;
    for r in rows {
        let s = |i: usize| {
            r[i].as_str()
                .map(str::to_string)
                .or_else(|| (!r[i].is_null()).then(|| r[i].to_string()))
        };
        let (Some(path), Some(channel), Some(seq), Some(id)) = (s(0), s(1), s(2), s(3)) else {
            continue;
        };
        let Ok(seq) = seq.trim_matches('"').parse::<i64>() else {
            continue;
        };
        if !app.has_channel(&channel)
            || !names::is_ulid(&id)
            || !path.starts_with(&format!("{}/Posts/", channel_dir(&channel)))
        {
            continue;
        }
        let e = LogEntry {
            channel,
            seq,
            id,
            path,
            revision: s(5),
            published: s(4),
        };
        let stub_of = (s(6).as_deref() == Some(crate::moves::MOVED))
            .then(|| s(7))
            .flatten();
        if s(6).as_deref() == Some(crate::moves::MOVED) && stub_of.is_none() {
            continue;
        }
        let imported = match &stub_of {
            Some(post) => app.st.import_moved(&e, post)?,
            None => app.st.import_post(&e)?,
        };
        if imported {
            n += 1;
        } else if app.st.post_by_id(&e.id)?.is_none() {
            tracing::warn!(
                "{}: seq {} of {} is already another post's; not imported",
                e.path,
                e.seq,
                e.channel
            );
        }
    }
    Ok(n)
}

// --- reading -----------------------------------------------------------------

/// `[[path]]` → `path`.
pub(crate) fn link_path(v: &Value) -> Option<String> {
    let s = v.as_str()?.trim();
    let inner = s.strip_prefix("[[")?.strip_suffix("]]")?;
    Some(inner.split('|').next()?.to_string())
}

pub(crate) fn file_kind(path: &str) -> &'static str {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "avif" | "svg" => "image",
        "mp4" | "m4v" | "webm" | "mov" => "video",
        "mp3" | "m4a" | "ogg" | "oga" | "opus" | "wav" | "flac" => "audio",
        "pdf" => "pdf",
        "md" => "markdown",
        _ => "file",
    }
}

/// A post as clients get it, with its body and rendered HTML.
pub(crate) fn post_json(app: &App, e: &LogEntry, note: &Value) -> Value {
    let p = &note["properties"];
    if p["type"].as_str() == Some(crate::moves::MOVED) {
        // Where a post was: its new channel is filled in when listed (it may move again).
        return json!({
            "id": e.id, "channel": e.channel, "seq": e.seq, "author": p["author"],
            "published": p["published"], "rationale": null, "summary": null, "reply_to": null,
            "mentions": [], "tags": [], "attachments": [], "path": e.path,
            "moved": { "id": p["moved_post"], "channel": p["moved_to_channel"],
                       "by": p["moved_by"], "at": p["moved"] },
        });
    }
    // A deleted post (D20): its place, never the note's text (clients say it themselves).
    let deleted = !p["deleted"].is_null();
    let body = if deleted {
        ""
    } else {
        note["body"].as_str().unwrap_or("")
    };
    let dir = e.path.rsplit_once('/').map(|(d, _)| d).unwrap_or("");
    let attachments: Vec<Value> = p["attachments"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(link_path)
                .filter(|p| names::safe_vault_path(p))
                .map(|path| {
                    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
                    let kind = file_kind(&path);
                    let mut v = json!({ "path": path, "name": name, "kind": kind,
                                        "url": format!("/files/{}", encode_path(&path)) });
                    if kind == "markdown" {
                        v["view"] = json!(format!("/vault/{}", encode_path(&path)));
                    }
                    v
                })
                .collect()
        })
        .unwrap_or_default();
    let list = |k: &str| p[k].as_array().cloned().unwrap_or_default();
    json!({
        "id": e.id,
        "channel": e.channel,
        "seq": e.seq,
        "author": p["author"],
        "published": p["published"],
        "rationale": p["rationale"],
        "summary": p["summary"],
        "reply_to": p["reply_to"],
        "mentions": list("mentions"),
        "tags": list("tags"),
        "attachments": attachments,
        // New versions of documents (D22): (file, previous) paths.
        "replaces": crate::documents::replaces_of(&e.id, p).into_iter().map(|(f, prev)| json!({
            "file": f, "previous": prev })).collect::<Vec<_>>(),
        "path": e.path,
        "moved_from": p["moved_from"].as_str().map(|c| json!({
            "channel": c, "seq": p["moved_from_seq"], "by": p["moved_by"], "at": p["moved"] })),
        // Edits (D17): the revision an edit is made against, when it last changed, and how
        // many earlier versions the vault keeps.
        "revision": note["revision"],
        "edited": p["edited"],
        "versions": p["versions"].as_array().map_or(0, |v| v.len()),
        // Attachments deleted for good (D19): who and when, never which.
        "removed_attachments": p["removed_attachments"].as_array().map(|a| a.iter().map(|r| json!({
            "by": r["by"], "at": r["at"] })).collect::<Vec<_>>()).unwrap_or_default(),
        // Deleted (D20): when; `erased` when deleted for good; `deleted_by` when it was an
        // administrator, not its author (D36).
        "deleted": p["deleted"],
        "deleted_by": p["deleted_by"],
        "erased": p["erased"],
        "body": body,
        "html": app.render(body, dir),
    })
}

/// Posts for log entries, from the cache or the vault, in order.
pub(crate) async fn load(app: &App, entries: &[LogEntry], full: bool) -> ApiResult<Vec<Value>> {
    let key = |e: &LogEntry| format!("{}@{}", e.path, e.revision.as_deref().unwrap_or(""));
    let missing: Vec<String> = {
        let c = app.post_cache.lock().unwrap();
        entries
            .iter()
            .filter(|e| !c.contains_key(&key(e)))
            .map(|e| e.path.clone())
            .collect()
    };
    if !missing.is_empty() {
        let notes = app.db.read_many(&missing).await?;
        let mut c = app.post_cache.lock().unwrap();
        if c.len() > 5000 {
            c.clear();
        }
        for n in notes {
            let path = n["path"].as_str().unwrap_or_default();
            if let Some(e) = entries.iter().find(|e| e.path == path) {
                // Cache only the revision Sideband published; an external edit is read fresh.
                let v = Arc::new(post_json(app, e, &n));
                let rev = n["revision"].as_str();
                let k = if rev == e.revision.as_deref() {
                    key(e)
                } else {
                    format!("{path}@external")
                };
                c.insert(k, v);
            }
        }
    }
    // Who has flagged each (D32): from the profiles, as they are now.
    let flagged: std::collections::HashMap<String, Vec<String>> = {
        let dir = app.people.read().unwrap();
        let mut m: std::collections::HashMap<String, Vec<String>> = Default::default();
        for p in dir.all() {
            for f in &p.flags {
                m.entry(f.clone()).or_default().push(p.handle.clone());
            }
        }
        m
    };
    let c = app.post_cache.lock().unwrap();
    Ok(entries
        .iter()
        .map(|e| {
            let found = c
                .get(&key(e))
                .or_else(|| c.get(&format!("{}@external", e.path)));
            match found {
                Some(v) => {
                    let mut v = (**v).clone();
                    // A note where a post was: where the post is now.
                    if let Some(now) = v["moved"]["id"]
                        .as_str()
                        .and_then(|id| app.st.post_by_id(id).ok().flatten())
                    {
                        v["moved"]["channel"] = json!(now.channel);
                        v["moved"]["seq"] = json!(now.seq);
                    }
                    // Documents change after a post is cached: what each attachment is now.
                    if let Some(atts) = v["attachments"].as_array_mut() {
                        for a in atts {
                            if let Some(d) = a["path"]
                                .as_str()
                                .and_then(|p| crate::documents::attachment_document(app, p))
                            {
                                a["document"] = d;
                            }
                        }
                    }
                    v["flagged_by"] = json!(flagged.get(&e.id).cloned().unwrap_or_default());
                    if !full {
                        let o = v.as_object_mut().unwrap();
                        o.remove("body");
                        o.remove("html");
                    }
                    v
                }
                None => json!({ "id": e.id, "channel": e.channel, "seq": e.seq, "path": e.path,
                                "missing": true }),
            }
        })
        .collect())
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// Posts after this seq ("since N"), oldest first.
    pub after: Option<i64>,
    /// Otherwise the newest posts before this seq (default: the newest).
    pub before: Option<i64>,
    pub limit: Option<i64>,
    /// `summary` (no body) or `full` (body and HTML). Default full.
    pub detail: Option<String>,
}

fn full_detail(detail: Option<&str>) -> ApiResult<bool> {
    match detail {
        None | Some("full") => Ok(true),
        Some("summary") => Ok(false),
        Some(_) => Err(ApiError::bad("detail is summary or full")),
    }
}

pub async fn list(app: &App, channel: &str, q: ListQuery) -> ApiResult<Value> {
    if !app.has_channel(channel) {
        return Err(ApiError::not_found("no such channel"));
    }
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let full = full_detail(q.detail.as_deref())?;
    let entries = match q.after {
        Some(a) => app.st.published_range(channel, a, i64::MAX, limit, false)?,
        None => app
            .st
            .published_range(channel, 0, q.before.unwrap_or(i64::MAX), limit, true)?,
    };
    let posts = load(app, &entries, full).await?;
    Ok(json!({ "channel": channel, "last_seq": app.st.last_seq(channel)?, "posts": posts }))
}

#[derive(Debug, Deserialize)]
pub struct RecentQuery {
    /// The newest posts published before this post (its id); default: the newest of all.
    pub before: Option<String>,
    pub limit: Option<i64>,
    /// `summary` (no body) or `full` (body and HTML). Default full.
    pub detail: Option<String>,
}

/// The newest posts of every channel, newest first: what happened lately, anywhere.
pub async fn recent(app: &App, q: RecentQuery) -> ApiResult<Value> {
    let limit = q.limit.unwrap_or(50).clamp(1, 200);
    let full = full_detail(q.detail.as_deref())?;
    let before = match q.before.as_deref() {
        None => None,
        Some(id) => Some(
            names::is_ulid(id)
                .then(|| app.st.post_by_id(id))
                .transpose()?
                .flatten()
                .ok_or_else(|| ApiError::bad("before: no such post"))?,
        ),
    };
    let entries = app.st.recent(before.as_ref(), limit)?;
    let posts = load(app, &entries, full).await?;
    Ok(json!({ "posts": posts }))
}

/// How many posts reply to each post given (`replies`), in any channel: for the web client,
/// which offers a post's conversation where there is one. Not for agents (MCP).
pub async fn add_reply_counts<'a>(
    app: &App,
    posts: impl IntoIterator<Item = &'a mut Value>,
) -> ApiResult<()> {
    let mut posts: Vec<&mut Value> = posts
        .into_iter()
        .filter(|p| p["id"].is_string() && p["missing"].is_null())
        .collect();
    let ids: Vec<String> = posts
        .iter()
        .filter_map(|p| p["id"].as_str().map(str::to_string))
        .collect();
    let mut counts: std::collections::HashMap<String, i64> = Default::default();
    for chunk in ids.chunks(200) {
        let r = app
            .db
            .query(
                "SELECT reply_to, COUNT(*) FROM documents
                 WHERE type = 'sideband-post' AND reply_to IN (:ids) GROUP BY reply_to",
                json!({ "ids": chunk }),
            )
            .await?;
        for row in r["rows"].as_array().into_iter().flatten() {
            let n = row[1]
                .as_i64()
                .or_else(|| row[1].as_str().and_then(|s| s.parse().ok()))
                .unwrap_or(0);
            if let Some(id) = row[0].as_str() {
                counts.insert(id.to_string(), n);
            }
        }
    }
    for p in posts.iter_mut() {
        let n = p["id"].as_str().and_then(|id| counts.get(id)).copied();
        p["replies"] = json!(n.unwrap_or(0));
    }
    Ok(())
}

/// At most this many posts in a conversation are shown.
const CONVERSATION_MAX: usize = 500;

/// A post's conversation: the post it replies to, and that one's, up to the first; then every
/// reply to any of them, in any channel. Oldest first, each with its word count instead of its
/// body: an outline to find posts by, not to read them in.
pub async fn conversation(app: &App, id: &str) -> ApiResult<Value> {
    let start = names::is_ulid(id)
        .then(|| app.st.post_by_id(id))
        .transpose()?
        .flatten()
        .ok_or_else(|| ApiError::not_found("no such post"))?;

    // Up to the first post. Notes edited outside Sideband could make a loop: each post once.
    let mut root = start;
    let mut seen = HashSet::from([root.id.clone()]);
    loop {
        let v = load(app, std::slice::from_ref(&root), false).await?;
        let Some(parent) = v[0]["reply_to"].as_str() else {
            break;
        };
        let Some(e) = names::is_ulid(parent)
            .then(|| app.st.post_by_id(parent))
            .transpose()?
            .flatten()
        else {
            break;
        };
        if !seen.insert(e.id.clone()) || seen.len() > CONVERSATION_MAX {
            break;
        }
        root = e;
    }

    // Down from it, a generation at a time.
    let mut entries = vec![root.clone()];
    let mut seen = HashSet::from([root.id.clone()]);
    let mut generation = vec![root.id.clone()];
    let mut truncated = false;
    while !generation.is_empty() && !truncated {
        let mut next = vec![];
        for chunk in generation.chunks(200) {
            let rows = app
                .db
                .query_all(
                    "SELECT path, id FROM documents WHERE type = 'sideband-post'
                     AND reply_to IN (:ids) AND path > :after ORDER BY path",
                    json!({ "ids": chunk }),
                )
                .await?;
            for r in rows {
                let Some(rid) = r[1].as_str() else { continue };
                if seen.contains(rid) {
                    continue;
                }
                if let Some(e) = app.st.post_by_id(rid)? {
                    if entries.len() >= CONVERSATION_MAX {
                        truncated = true;
                        break;
                    }
                    seen.insert(e.id.clone());
                    next.push(e.id.clone());
                    entries.push(e);
                }
            }
        }
        generation = next;
    }
    entries.sort_by(|a, b| a.published.cmp(&b.published).then(a.id.cmp(&b.id)));

    let mut posts = load(app, &entries, true).await?;
    for p in &mut posts {
        if let Some(o) = p.as_object_mut() {
            let words = o
                .remove("body")
                .and_then(|b| b.as_str().map(|s| s.split_whitespace().count()))
                .unwrap_or(0);
            o.remove("html");
            o.insert("words".into(), json!(words));
        }
    }
    Ok(json!({ "root": root.id, "posts": posts, "truncated": truncated }))
}

pub async fn get(app: &App, id: &str) -> ApiResult<Value> {
    let e = names::is_ulid(id)
        .then(|| app.st.post_by_id(id))
        .transpose()?
        .flatten()
        .ok_or_else(|| ApiError::not_found("no such post"))?;
    let mut v = load(app, std::slice::from_ref(&e), true).await?;
    Ok(v.remove(0))
}

//! Following the vault with VaultDB's `changes` (PLAN.md §2, external edits).
//!
//! Sideband's own writes are recognised by the (path, revision) each returned, never by
//! `origin` (other VaultDB clients share it). A change to a path whose write is still in
//! flight is held and looked at again once the write has returned. External changes get the
//! suggested defaults of PLAN.md §2: scratchpads and profiles are re-read and pushed to
//! clients; posts and attachments changed outside Sideband are flagged, not republished.

use std::time::{Duration, Instant};

use serde_json::{Value, json};

use crate::app::{App, Event, Shared};
use crate::participants::person_from;
use crate::state::Own;

const CURSOR: &str = "changes_cursor";

/// The cursor to follow from: the stored one, or "now". Call before loading anything
/// from the vault, so nothing that changes during startup is missed.
pub async fn start_cursor(app: &App) -> anyhow::Result<String> {
    if let Some(c) = app.st.get_meta(CURSOR)? {
        return Ok(c);
    }
    let r = app.db.changes(None, 0.0).await?;
    let c = r["cursor"].as_str().unwrap_or_default().to_string();
    app.st.set_meta(CURSOR, &c)?;
    Ok(c)
}

/// Every file in the vault, for link resolution.
pub async fn load_files(app: &App) -> anyhow::Result<usize> {
    let rows = app
        .db
        .query_all(
            "SELECT path FROM files WHERE path > :after ORDER BY path",
            json!({}),
        )
        .await?;
    let v = crate::render::Vault::new(rows.iter().filter_map(|r| r[0].as_str().map(String::from)));
    let n = v.len();
    *app.files.write().unwrap() = v;
    Ok(n)
}

/// What to do with an external change to `path` (suggested defaults, PLAN.md §2).
fn policy(path: &str) -> &'static str {
    let parts: Vec<&str> = path.split('/').collect();
    match parts.as_slice() {
        ["Channels", _, "Posts", ..] => "flag",
        ["Channels", _, "Documents", ..] => "flag",
        ["Channels", _, "Versions", ..] => "flag",
        ["Attachments", ..] => "flag",
        ["Versions", ..] => "flag",
        ["Channels", _, "Scratchpad", _] => "scratchpad",
        ["Channels", _, "Scratchpad", "Removed", _, _] => "scratchpad",
        ["Channels", _, "_channel.md"] => "channel",
        ["Channels", _, "Wiki", _] => "wiki",
        ["Participants", _] => "profile",
        ["Sideband", "app.md" | "icon.png"] => "app",
        _ => "ignore",
    }
}

/// Follow forever. Errors are logged and retried after a pause.
pub async fn run(app: Shared, mut cursor: String) {
    let mut held: Vec<(Value, Instant)> = vec![];
    let mut backoff = Duration::from_secs(1);
    loop {
        // Held changes first: their writes may have returned by now.
        let mut still = vec![];
        for (ch, since) in held.drain(..) {
            match handle(&app, &ch).await {
                Ok(true) => {}
                Ok(false) if since.elapsed() > Duration::from_secs(30) => {
                    tracing::warn!(
                        "change to {} held 30 s for a write that never returned",
                        ch["path"]
                    );
                }
                Ok(false) => still.push((ch, since)),
                Err(e) => tracing::warn!("change to {}: {e:#}", ch["path"]),
            }
        }
        held = still;

        let wait = if held.is_empty() { 50.0 } else { 0.5 };
        let r = match app.db.changes(Some(&cursor), wait).await {
            Ok(r) => {
                backoff = Duration::from_secs(1);
                r
            }
            Err(e) => {
                tracing::warn!("following changes: {e}; retrying in {backoff:?}");
                tokio::time::sleep(backoff).await;
                backoff = (backoff * 2).min(Duration::from_secs(60));
                continue;
            }
        };
        if r["reset"].as_bool() == Some(true) {
            tracing::warn!(
                "changes were reset (index rebuilt, or away too long): reloading from the vault"
            );
            if let Err(e) = reload(&app).await {
                tracing::error!("reloading after a reset: {e:#}");
            }
        }
        for ch in r["changes"].as_array().cloned().unwrap_or_default() {
            match handle(&app, &ch).await {
                Ok(true) => {}
                Ok(false) => held.push((ch, Instant::now())),
                Err(e) => tracing::warn!("change to {}: {e:#}", ch["path"]),
            }
        }
        if let Some(c) = r["cursor"].as_str() {
            cursor = c.to_string();
            if let Err(e) = app.st.set_meta(CURSOR, &cursor) {
                tracing::error!("saving the changes cursor: {e:#}");
            }
        }
    }
}

/// Everything loaded from the vault again: files, profiles, posts missing from the log.
pub async fn reload(app: &App) -> anyhow::Result<()> {
    let files = load_files(app).await?;
    let people = crate::participants::load(app).await?;
    // Channels before posts: only posts of a described channel are imported.
    let channels = crate::channels::load(app).await?;
    let imported = crate::posts::import_from_vault(app).await?;
    let documents = crate::documents::load(app).await?;
    crate::branding::load(app).await?;
    tracing::info!(
        "vault: {files} files, {people} participants, {channels} channels, {imported} posts imported into the log, {documents} documents"
    );
    Ok(())
}

/// Apply one change. `Ok(false)`: a write of Sideband's to this path is still in flight; hold it.
async fn handle(app: &App, ch: &Value) -> anyhow::Result<bool> {
    let path = ch["path"].as_str().unwrap_or("");
    let kind = ch["kind"].as_str().unwrap_or("");
    let old = ch["old_path"].as_str();

    // The file index follows every change, Sideband's own included.
    {
        let mut idx = app.files.write().unwrap();
        match kind {
            "deleted" => idx.remove(path),
            "moved" => {
                if let Some(o) = old {
                    idx.remove(o);
                }
                idx.insert(path.to_string());
            }
            _ => idx.insert(path.to_string()),
        }
    }

    let rev = if kind == "deleted" {
        Some("deleted")
    } else {
        ch["revision"].as_str()
    };
    match app.st.classify(path, rev)? {
        Own::Yes => return Ok(true),
        Own::InFlight => return Ok(false),
        Own::No => {}
    }

    // A move counts for both ends: a post moved out of its channel is still a post changed.
    let mut action = policy(path);
    if let Some(o) = old {
        let from = policy(o);
        if action == "ignore" || from == "flag" {
            action = from;
        }
    }
    match action {
        "flag" => {
            tracing::warn!("{path}: {kind} outside Sideband (posts are history; not republished)");
            // An administrator's change to a post: its documents as it says now (D22).
            if kind != "deleted" && path.starts_with("Channels/") && path.contains("/Posts/") {
                crate::documents::refresh_path(app, path).await;
            }
            app.emit(Event::External {
                path: path.into(),
                kind: kind.into(),
                action: "flagged".into(),
            });
        }
        "scratchpad" => {
            let parts: Vec<&str> = path.split('/').collect();
            // `<ch>/Scratchpad/<handle>.md`, or a removed entry `…/Removed/<handle>/<id>.md`.
            let author = match parts.as_slice() {
                [_, _, _, "Removed", h, _] => Some(*h),
                [_, _, _, file] => file.strip_suffix(".md"),
                _ => None,
            };
            if let (Some(channel), Some(author)) = (parts.get(1), author) {
                app.emit(Event::Scratchpad {
                    channel: channel.to_string(),
                    author: author.into(),
                });
            }
        }
        "wiki" => {
            // A page saved, made, deleted or renamed in Obsidian or another program: no
            // version kept (D26(4)), but clients hear of it.
            let to = crate::wiki::page_of(path);
            let from = old.and_then(crate::wiki::page_of);
            let (channel, page, action, to) = match (kind, from, to) {
                ("deleted", _, Some((c, p))) => (c, p, "deleted", None),
                ("moved", Some((c, p)), Some((c2, t))) if c == c2 => {
                    (c, p, "retitled", Some(t.to_string()))
                }
                ("moved", Some((c, p)), None) => (c, p, "deleted", None),
                (_, _, Some((c, p))) => (c, p, "saved", None),
                _ => return Ok(true),
            };
            app.emit(Event::Wiki {
                channel: channel.into(),
                page: page.into(),
                action: action.into(),
                to,
            });
        }
        "app" => {
            crate::branding::load(app).await?;
            app.emit(Event::App);
        }
        "profile" => {
            let gone = app.people.write().unwrap().remove_path(old.unwrap_or(path));
            let had_flags = gone.as_ref().map(|p| p.flags.clone()).unwrap_or_default();
            if kind != "deleted"
                && let Some(n) = app.db.read_note(path).await?
                && let Some(p) = person_from(path, &n["properties"])
            {
                let handle = p.handle.clone();
                let flags_changed = p.flags != had_flags;
                if !app.people.write().unwrap().add(p) {
                    tracing::warn!(
                        "{path}: handle or user already taken by another profile; ignored"
                    );
                }
                if flags_changed {
                    app.emit(Event::Flags {
                        handle: handle.clone(),
                    });
                }
                app.emit(Event::Participant { handle });
            } else if let Some(p) = gone {
                tracing::warn!("{path}: profile of {} {kind} outside Sideband", p.handle);
                if !p.flags.is_empty() {
                    app.emit(Event::Flags {
                        handle: p.handle.clone(),
                    });
                }
                app.emit(Event::Participant { handle: p.handle });
            }
        }
        "channel" => {
            // A description made, edited, moved or deleted in Obsidian or another program.
            let mut names: Vec<&str> = vec![];
            if let Some(n) = old.and_then(crate::channels::name_of) {
                names.push(n);
            }
            if let Some(n) = crate::channels::name_of(path)
                && !names.contains(&n)
            {
                names.push(n);
            }
            for name in names {
                match crate::channels::reload(app, name).await? {
                    Some(_) => tracing::info!("{path}: channel {name} {kind} outside Sideband"),
                    None => tracing::warn!(
                        "channel {name}: its description is gone ({kind} outside Sideband); \
                         it is no longer listed, and its posts stay in the vault"
                    ),
                }
                app.redraw_map(name);
                app.emit(Event::Channel { name: name.into() });
            }
        }
        _ => {}
    }
    Ok(true)
}

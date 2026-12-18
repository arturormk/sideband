//! Scratchpads (§11, C19, D10): one file per author per channel,
//! `Channels/<ch>/Scratchpad/<handle>.md`; an entry is a `##` section named by its heading.
//!
//! A participant changes only its own file. A client sends the entry as it last saw it
//! (`expected`); if the entry changed since (in Obsidian, say), that is an entry conflict,
//! reported with the current text and never overwritten. A 409 from VaultDB for a change
//! elsewhere in the file is retried on the new revision.
//!
//! An author removes an entry in one of two ways (D21), as a post is deleted (D20): **keeping
//! it**, as one note per removed entry, `Channels/<ch>/Scratchpad/Removed/<handle>/<id>.md`
//! (`type: sideband-scratchpad-removed`, `heading`, `removed`; the body is its text), which
//! anyone can read and its author can later delete for good; or **for good**, leaving no copy
//! in the vault. Either way the scratchpad file is rewritten without it, in the same `batch`.

use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Event, now};
use crate::deletions::History;
use crate::names::{check_handle, check_heading};
use crate::participants::Member;
use crate::posts::channel_dir;
use crate::vaultdb;

pub fn folder(channel: &str) -> String {
    format!("{}/Scratchpad", channel_dir(channel))
}

/// A removed entry, kept (D21).
pub const REMOVED: &str = "sideband-scratchpad-removed";

/// Where an author's removed entries are kept in a channel.
pub fn removed_dir(channel: &str, handle: &str) -> String {
    format!("{}/Removed/{handle}", folder(channel))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Section {
    pub heading: String,
    /// Lines of the body (0-based): the heading line, and the first line after the section.
    pub start: usize,
    pub end: usize,
    pub text: String,
}

/// The `##` sections of a body, ignoring headings inside code blocks. A `#` heading ends a
/// section; `###` and deeper belong to it.
pub fn sections(body: &str) -> Vec<Section> {
    let lines: Vec<&str> = body.lines().collect();
    let mut out: Vec<Section> = vec![];
    let mut fence: Option<String> = None;
    let close = |out: &mut Vec<Section>, end: usize| {
        if let Some(s) = out.last_mut()
            && s.end == usize::MAX
        {
            s.end = end;
            s.text = lines[s.start + 1..end].join("\n").trim().to_string();
        }
    };
    for (i, l) in lines.iter().enumerate() {
        let t = l.trim_start();
        if let Some(f) = &fence {
            if t.starts_with(f.as_str()) {
                fence = None;
            }
            continue;
        }
        if t.starts_with("```") || t.starts_with("~~~") {
            fence = Some(t[..3].to_string());
            continue;
        }
        if let Some(h) = l.strip_prefix("## ") {
            close(&mut out, i);
            out.push(Section {
                heading: h.trim().to_string(),
                start: i,
                end: usize::MAX,
                text: String::new(),
            });
        } else if l.starts_with("# ") || *l == "#" || *l == "##" {
            close(&mut out, i);
        }
    }
    close(&mut out, lines.len());
    out
}

/// An entry's text may not contain `#` or `##` headings: they would end the entry.
fn check_text(text: &str) -> ApiResult<()> {
    if text.len() > 64 * 1024 {
        return Err(ApiError::new(
            413,
            "too_large",
            "an entry is at most 64 KiB",
        ));
    }
    let probe = format!("## x\n{text}");
    let s = sections(&probe);
    if s.len() != 1 || s[0].end != probe.lines().count() {
        return Err(ApiError::bad(
            "an entry can't contain '#' or '##' headings; use '###'",
        ));
    }
    Ok(())
}

fn path_of(channel: &str, handle: &str) -> String {
    format!("{}/{handle}.md", folder(channel))
}

async fn read(app: &App, path: &str, part: &str) -> Result<Option<Value>, vaultdb::Error> {
    match app
        .db
        .call("read_note", json!({ "path": path, "part": part }))
        .await
    {
        Ok(v) => Ok(Some(v)),
        Err(e) if e.kind() == "not_found" => Ok(None),
        Err(e) => Err(e),
    }
}

/// A scratchpad file's entries, rendered.
fn entries(app: &App, channel: &str, body: &str) -> Vec<Value> {
    let dir = folder(channel);
    sections(body)
        .into_iter()
        .map(|s| json!({ "heading": s.heading, "text": s.text, "html": app.render(&s.text, &dir) }))
        .collect()
}

/// Every scratchpad with entries in the channels that aren't archived, most recently changed
/// first: an overview, so nobody has to open each channel to learn there is something to read.
/// Removed entries stay with their channel's scratchpad.
pub async fn list_all(app: &App) -> ApiResult<Value> {
    let rows = app
        .db
        .query_all(
            "SELECT path, folder, modified FROM documents
               WHERE folder LIKE 'Channels/%/Scratchpad' AND path > :after ORDER BY path",
            json!({}),
        )
        .await?;
    let mut found = vec![]; // (path, channel, author, modified)
    {
        let reg = app.channels.read().unwrap();
        for r in &rows {
            let (Some(path), Some(dir)) = (r[0].as_str(), r[1].as_str()) else {
                continue;
            };
            let Some(channel) = dir
                .strip_prefix("Channels/")
                .and_then(|d| d.strip_suffix("/Scratchpad"))
            else {
                continue;
            };
            if !reg.get(channel).is_some_and(|c| !c.archived) || folder(channel) != dir {
                continue;
            }
            let Some(author) = path
                .strip_prefix(&format!("{dir}/"))
                .and_then(|f| f.strip_suffix(".md"))
                .filter(|a| check_handle(a).is_ok())
            else {
                continue;
            };
            found.push((
                path.to_string(),
                channel.to_string(),
                author.to_string(),
                r[2].clone(),
            ));
        }
    }
    let paths: Vec<String> = found.iter().map(|f| f.0.clone()).collect();
    let notes = app.db.read_many(&paths).await?;
    let mut pads = vec![];
    for n in notes {
        let Some((_, channel, author, modified)) = found.iter().find(|f| n["path"] == *f.0) else {
            continue;
        };
        let entries = entries(app, channel, n["body"].as_str().unwrap_or(""));
        if !entries.is_empty() {
            pads.push(
                json!({ "channel": channel, "author": author, "modified": modified,
                              "entries": entries }),
            );
        }
    }
    pads.sort_by(|a, b| b["modified"].as_str().cmp(&a["modified"].as_str()));
    Ok(json!({ "scratchpads": pads }))
}

/// Every scratchpad of a channel, entries rendered.
pub async fn list(app: &App, channel: &str) -> ApiResult<Value> {
    if !app.has_channel(channel) {
        return Err(ApiError::not_found("no such channel"));
    }
    let rows = app
        .db
        .query_all(
            "SELECT path FROM documents WHERE folder = :folder AND path > :after ORDER BY path",
            json!({ "folder": folder(channel) }),
        )
        .await?;
    let paths: Vec<String> = rows
        .iter()
        .filter_map(|r| r[0].as_str().map(String::from))
        .collect();
    let notes = app.db.read_many(&paths).await?;
    let mut pads = vec![];
    for n in notes {
        let path = n["path"].as_str().unwrap_or_default();
        let Some(author) = path.rsplit('/').next().and_then(|f| f.strip_suffix(".md")) else {
            continue;
        };
        if check_handle(author).is_err() {
            continue;
        }
        let entries = entries(app, channel, n["body"].as_str().unwrap_or(""));
        pads.push(
            json!({ "author": author, "path": path, "revision": n["revision"],
                          "entries": entries, "removed": [] }),
        );
    }
    // Removed entries kept by their authors (D21), newest first.
    let lo = format!("{}/Removed/", folder(channel));
    let rows = app
        .db
        .query_all(
            "SELECT path FROM documents WHERE type = :type AND path >= :lo AND path < :hi
               AND path > :after ORDER BY path",
            json!({ "type": REMOVED, "lo": lo, "hi": format!("{}/Removed0", folder(channel)) }),
        )
        .await?;
    let paths: Vec<String> = rows
        .iter()
        .filter_map(|r| r[0].as_str().map(String::from))
        .collect();
    let mut removed = app.db.read_many(&paths).await?;
    removed.sort_by(|a, b| b["path"].as_str().cmp(&a["path"].as_str()));
    for n in removed {
        let path = n["path"].as_str().unwrap_or_default();
        let parts: Vec<&str> = path.strip_prefix(&lo).unwrap_or("").split('/').collect();
        let [author, file] = parts.as_slice() else {
            continue;
        };
        let Some(id) = file
            .strip_suffix(".md")
            .filter(|i| crate::names::is_ulid(i))
        else {
            continue;
        };
        let p = &n["properties"];
        if check_handle(author).is_err() || p["author"].as_str() != Some(*author) {
            continue;
        }
        let text = n["body"].as_str().unwrap_or("").trim().to_string();
        let entry = json!({ "id": id, "heading": p["heading"], "removed": p["removed"],
                            "html": app.render(&text, &folder(channel)), "text": text });
        match pads.iter_mut().find(|x| x["author"] == *author) {
            Some(pad) => pad["removed"].as_array_mut().unwrap().push(entry),
            None => pads.push(json!({ "author": author, "path": null, "revision": null,
                                      "entries": [], "removed": [entry] })),
        }
    }
    Ok(json!({ "channel": channel, "scratchpads": pads }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EntryInput {
    pub heading: String,
    #[serde(default)]
    pub text: String,
    /// The entry as the client last saw it: `null` for a new entry. Left out: not checked.
    #[serde(default, with = "double_option")]
    pub expected: Option<Option<String>>,
}

mod double_option {
    use serde::{Deserialize, Deserializer};
    pub fn deserialize<'de, D: Deserializer<'de>>(
        d: D,
    ) -> Result<Option<Option<String>>, D::Error> {
        Option::<String>::deserialize(d).map(Some)
    }
}

fn conflict(current: Option<&str>) -> ApiError {
    ApiError::new(
        409,
        "entry_conflict",
        "the entry changed since you saw it; nothing was written",
    )
    .with(json!({ "current": current }))
}

/// Check the client's `expected` against the entry now.
fn check_expected(expected: &Option<Option<String>>, current: Option<&str>) -> ApiResult<()> {
    match expected {
        None => Ok(()),
        Some(e) if e.as_deref().map(str::trim) == current.map(str::trim) => Ok(()),
        Some(_) => Err(conflict(current)),
    }
}

/// Add or change one of the caller's entries.
pub async fn put(app: &App, m: &Member, channel: &str, input: EntryInput) -> ApiResult<Value> {
    app.open_channel(channel)?;
    check_heading(&input.heading).map_err(|e| ApiError::bad(e.to_string()))?;
    let text = input.text.trim().to_string();
    check_text(&text)?;
    app.allow(
        &m.handle,
        "scratchpad",
        app.cfg.limits.scratchpad_edits_per_minute,
    )?;
    let path = path_of(channel, &m.handle);
    for _ in 0..5 {
        let (op, args) = match read(app, &path, "body").await? {
            None => {
                check_expected(&input.expected, None)?;
                let props = json!({ "type": "sideband-scratchpad", "channel": channel, "author": m.handle });
                let body = format!("## {}\n\n{text}\n", input.heading);
                (
                    "create_note",
                    json!({ "path": path, "properties": props, "body": body }),
                )
            }
            Some(n) => {
                let body = n["body"].as_str().unwrap_or("");
                let rev = n["revision"].as_str().unwrap_or("");
                let found: Vec<Section> = sections(body)
                    .into_iter()
                    .filter(|s| s.heading == input.heading)
                    .collect();
                if found.len() > 1 {
                    return Err(ApiError::new(
                        409,
                        "duplicate_heading",
                        "your scratchpad has this heading twice; fix the file (or ask a person to)",
                    ));
                }
                let current = found.first().map(|s| s.text.as_str());
                check_expected(&input.expected, current)?;
                if current == Some(text.as_str()) {
                    return Ok(json!({ "heading": input.heading, "text": text, "changed": false }));
                }
                let edit = match current {
                    Some(_) => {
                        json!({ "op": "replace_section", "heading": format!("## {}", input.heading),
                                       "text": text })
                    }
                    None => {
                        json!({ "op": "append", "text": format!("\n## {}\n\n{text}", input.heading) })
                    }
                };
                (
                    "edit_body",
                    json!({ "path": path, "expected_revision": rev, "edits": [edit] }),
                )
            }
        };
        match write(app, &path, op, args).await? {
            Some(_) => {
                app.emit(Event::Scratchpad {
                    channel: channel.into(),
                    author: m.handle.clone(),
                });
                return Ok(json!({ "heading": input.heading, "text": text, "changed": true }));
            }
            None => continue, // changed meanwhile: look again
        }
    }
    Err(ApiError::new(
        503,
        "busy",
        "the scratchpad keeps changing; try again",
    ))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteInput {
    pub heading: String,
    #[serde(default, with = "double_option")]
    pub expected: Option<Option<String>>,
    /// `keep`: kept as a removed entry; `erase` (the default): no copy left in the vault.
    #[serde(default)]
    pub history: Option<History>,
}

/// Remove one of the caller's entries: kept as a removed entry, or for good (D21). In archived
/// channels too: what must not stay must go wherever it is.
pub async fn delete(app: &App, m: &Member, channel: &str, input: DeleteInput) -> ApiResult<Value> {
    if !app.has_channel(channel) {
        return Err(ApiError::not_found("no such channel"));
    }
    let history = input.history.unwrap_or(History::Erase);
    app.allow(
        &m.handle,
        "scratchpad",
        app.cfg.limits.scratchpad_edits_per_minute,
    )?;
    let path = path_of(channel, &m.handle);
    for _ in 0..5 {
        let Some(n) = read(app, &path, "all").await? else {
            return Err(ApiError::not_found("no such entry"));
        };
        let content = n["content"].as_str().unwrap_or("");
        let rev = n["revision"].as_str().unwrap_or("");
        let body_line = n["body_line"].as_u64().unwrap_or(1).saturating_sub(1) as usize;
        let lines: Vec<&str> = content.lines().collect();
        let body = lines.get(body_line..).unwrap_or_default().join("\n");
        let found: Vec<Section> = sections(&body)
            .into_iter()
            .filter(|s| s.heading == input.heading)
            .collect();
        let s = match found.as_slice() {
            [] => return Err(ApiError::not_found("no such entry")),
            [s] => s.clone(),
            _ => {
                return Err(ApiError::new(
                    409,
                    "duplicate_heading",
                    "your scratchpad has this heading twice",
                ));
            }
        };
        check_expected(&input.expected, Some(&s.text))?;
        let mut kept: Vec<&str> = lines[..body_line + s.start].to_vec();
        while kept.len() > body_line && kept.last().is_some_and(|l| l.trim().is_empty()) {
            kept.pop();
        }
        let rest = &lines[(body_line + s.end).min(lines.len())..];
        if !rest.is_empty() && kept.len() > body_line {
            kept.push("");
        }
        kept.extend_from_slice(rest);
        let mut new = kept.join("\n");
        new.push('\n');
        let rewrite = json!({ "path": path, "content": new, "expected_revision": rev });
        let done = match history {
            History::Erase => write(app, &path, "replace_note", rewrite).await?.is_some(),
            History::Keep => {
                let kept_path = format!(
                    "{}/{}.md",
                    removed_dir(channel, &m.handle),
                    ulid::Ulid::new()
                );
                let mut copy = rewrite.clone();
                copy["op"] = json!("replace_note");
                let steps = json!([
                    { "op": "create_note", "path": kept_path,
                      "properties": { "type": REMOVED, "channel": channel, "author": m.handle,
                                      "heading": s.heading, "removed": now() },
                      "body": format!("{}\n", s.text) },
                    copy,
                ]);
                write_batch(app, &[&kept_path, &path], steps)
                    .await?
                    .is_some()
            }
        };
        if done {
            app.emit(Event::Scratchpad {
                channel: channel.into(),
                author: m.handle.clone(),
            });
            if history == History::Erase {
                // The log names where, never the heading: an administrator purges copies.
                tracing::info!(
                    "{} deleted a scratchpad entry in {channel} for good (sideband-purge: {channel}/{})",
                    m.handle,
                    m.handle
                );
            }
            return Ok(json!({ "heading": input.heading, "deleted": true,
                              "kept": history == History::Keep }));
        }
    }
    Err(ApiError::new(
        503,
        "busy",
        "the scratchpad keeps changing; try again",
    ))
}

/// Delete one of the caller's removed entries for good (D21).
pub async fn erase_removed(app: &App, m: &Member, channel: &str, id: &str) -> ApiResult<Value> {
    if !app.has_channel(channel) {
        return Err(ApiError::not_found("no such channel"));
    }
    if !crate::names::is_ulid(id) {
        return Err(ApiError::not_found("no such removed entry"));
    }
    app.allow(
        &m.handle,
        "scratchpad",
        app.cfg.limits.scratchpad_edits_per_minute,
    )?;
    let path = format!("{}/{id}.md", removed_dir(channel, &m.handle));
    let Some(n) = read(app, &path, "body").await? else {
        return Err(ApiError::not_found("no such removed entry (yours?)"));
    };
    if n["properties"]["type"].as_str() != Some(REMOVED) {
        return Err(ApiError::not_found("no such removed entry"));
    }
    let steps = json!([{ "op": "delete_note", "path": path, "permanent": true }]);
    if write_batch(app, &[&path], steps).await?.is_none() {
        return Err(ApiError::new(
            409,
            "changed",
            "it changed meanwhile; try again",
        ));
    }
    app.files.write().unwrap().remove(&path);
    crate::removals::drop_if_empty(app, &removed_dir(channel, &m.handle)).await;
    app.emit(Event::Scratchpad {
        channel: channel.into(),
        author: m.handle.clone(),
    });
    tracing::info!(
        "{} deleted a removed scratchpad entry in {channel} for good (sideband-purge: {channel}/{})",
        m.handle,
        m.handle
    );
    Ok(json!({ "id": id, "deleted": true }))
}

/// Several of Sideband's own writes in one `batch`, recorded. `Ok(None)`: a file changed
/// meanwhile (409); nothing was written.
pub(crate) async fn write_batch(
    app: &App,
    paths: &[&str],
    steps: Value,
) -> ApiResult<Option<Value>> {
    for p in paths {
        app.st.write_in_flight(p, &now())?;
    }
    match app.db.write("batch", json!({ "steps": steps })).await {
        Ok(r) => {
            for f in r["files"].as_array().into_iter().flatten() {
                if let Some(fp) = f["path"].as_str() {
                    app.st
                        .write_done(fp, f["revision"].as_str().unwrap_or("deleted"))?;
                    if f["revision"].is_string() {
                        app.files.write().unwrap().insert(fp.to_string());
                    }
                }
            }
            if let Some(w) = r["warning"].as_str() {
                tracing::warn!("batch: {w}");
            }
            Ok(Some(r))
        }
        Err(e) => {
            if e.definitely_not_applied() {
                for p in paths {
                    app.st.write_abandoned(p)?;
                }
            }
            if e.kind() == "conflict" {
                return Ok(None);
            }
            Err(e.into())
        }
    }
}

/// One write, recorded as Sideband's own. `Ok(None)` on a revision conflict (re-read and retry).
/// One of Sideband's own writes to `path`, recorded so `changes` recognises it. `Ok(None)`:
/// the file changed meanwhile (409), or already exists (`create_note`).
pub(crate) async fn write(
    app: &App,
    path: &str,
    op: &str,
    args: Value,
) -> ApiResult<Option<Value>> {
    app.st.write_in_flight(path, &now())?;
    match app.db.write(op, args).await {
        Ok(r) => {
            app.st
                .write_done(path, r["revision"].as_str().unwrap_or_default())?;
            if let Some(c) = r["preserved_external_copy"].as_str() {
                tracing::warn!(
                    "{path}: another program saved during the write; its version is in {c}"
                );
            }
            app.files.write().unwrap().insert(path.to_string());
            Ok(Some(r))
        }
        Err(e) => {
            if e.definitely_not_applied() {
                app.st.write_abandoned(path)?;
            }
            let exists = e.kind() == "bad_request" && e.to_string().contains("already exists");
            if e.kind() == "conflict" || exists {
                return Ok(None);
            }
            Err(e.into())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sections_skip_code_and_end_at_h1() {
        let b = "intro\n## A\n\none\n### sub\n```\n## not\n```\n## B\ntwo\n# End\nafter\n## C\n";
        let s = sections(b);
        let h: Vec<&str> = s.iter().map(|x| x.heading.as_str()).collect();
        assert_eq!(h, ["A", "B", "C"]);
        assert_eq!(s[0].text, "one\n### sub\n```\n## not\n```");
        assert_eq!(s[1].text, "two");
        assert_eq!(s[2].text, "");
    }

    #[test]
    fn entry_text_cannot_split_the_entry() {
        assert!(check_text("fine\n### deeper").is_ok());
        assert!(check_text("```\n## in code\n```").is_ok());
        assert!(check_text("x\n## other").is_err());
        assert!(check_text("# top").is_err());
    }
}

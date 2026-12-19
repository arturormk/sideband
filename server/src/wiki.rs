//! A channel's wiki (D26): shared Markdown pages that any participant edits in place, the
//! channel's maintained reference.
//!
//! Pages are `Channels/<ch>/Wiki/<Page name>.md`, a flat folder; the file name is the title and
//! `Home` is the entry page. Pages link to each other relative to their folder, `[[./Page]]`,
//! which Obsidian and VaultDB resolve in the page's own folder whatever else the vault holds.
//!
//! A page is saved whole, at the revision its editor saw. Before each save the page's file is
//! kept, byte for byte, as `Channels/<ch>/Wiki Versions/<Page name>/v<n>.md`, and the page's
//! `history.md` there gets a line: who, when, what. The copy, the save and the line are one
//! `batch`. The page as it is now is version `n + 1`, after its kept versions.
//!
//! A retitle is VaultDB's `move_note` at the page's revision, which rewrites every link to the
//! page in one transaction (path links in posts too: where something is filed, as D16), then a
//! line in the history and a move of the versions folder. Those last two are separate writes; a
//! retitle cut short between them is finished from the history's last line when the wiki is
//! next listed. A delete keeps the page's last text as a version (`keep`), or deletes the page
//! and its versions for good (`erase`). A page made later with a kept history's name continues
//! it.
//!
//! Wiki writes of a channel take a lock of their own. Pages edited outside Sideband (Obsidian,
//! sync) are administrators' changes: followed, but no version is kept (D22(7)).

use std::cmp::Ordering;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Event, now};
use crate::deletions::History;
use crate::names::check_page;
use crate::participants::Member;
use crate::posts::channel_dir;
use crate::scratchpad::write_batch;

/// A page's history file.
pub const HISTORY: &str = "sideband-wiki-history";
/// The entry page: made on its first save, never retitled.
pub const HOME: &str = "Home";

pub fn wiki_dir(channel: &str) -> String {
    format!("{}/Wiki", channel_dir(channel))
}

fn versions_root(channel: &str) -> String {
    format!("{}/Wiki Versions", channel_dir(channel))
}

/// A page named in a request: one file name in the wiki's folder, nothing that could reach
/// elsewhere (`/`, `\`, a leading dot, control characters). Names made in Obsidian that
/// [`check_page`] would refuse still open; new names and retitles are checked in full.
fn one_page(page: &str) -> ApiResult<()> {
    let ok = !page.is_empty()
        && page.len() <= 255
        && !page.starts_with('.')
        && !page.contains(['/', '\\'])
        && !page.chars().any(char::is_control)
        && crate::names::safe_vault_path(&page_path("x", page));
    if ok { Ok(()) } else { Err(no_page()) }
}

fn page_path(channel: &str, page: &str) -> String {
    format!("{}/{page}.md", wiki_dir(channel))
}

fn versions_dir(channel: &str, page: &str) -> String {
    format!("{}/{page}", versions_root(channel))
}

fn history_path(channel: &str, page: &str) -> String {
    format!("{}/history.md", versions_dir(channel, page))
}

/// `Channels/<ch>/Wiki/<page>.md` → (channel, page).
pub fn page_of(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix("Channels/")?;
    let (channel, rest) = rest.split_once('/')?;
    let file = rest.strip_prefix("Wiki/")?;
    let page = file.strip_suffix(".md")?;
    (!page.is_empty() && !page.contains('/') && !page.starts_with('.')).then_some((channel, page))
}

fn lock(app: &App, channel: &str) -> std::sync::Arc<tokio::sync::Mutex<()>> {
    // Channel names have no `/`: this key is no channel's.
    app.channel_lock(&format!("wiki/{channel}"))
}

fn same_name(a: &str, b: &str) -> bool {
    a.to_lowercase() == b.to_lowercase()
}

/// Names in a natural order, case ignored, `Home` first.
fn by_name(a: &str, b: &str) -> Ordering {
    let home = |n: &str| !same_name(n, HOME);
    home(a)
        .cmp(&home(b))
        .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
        .then_with(|| a.cmp(b))
}

/// Every file under `dir/`, with its folder and when it changed.
async fn files_under(app: &App, dir: &str) -> ApiResult<Vec<(String, String, Value)>> {
    let rows = app
        .db
        .query_all(
            "SELECT path, folder, modified FROM files
               WHERE path >= :lo AND path < :hi AND path > :after ORDER BY path",
            json!({ "lo": format!("{dir}/"), "hi": format!("{dir}0") }),
        )
        .await?;
    Ok(rows
        .into_iter()
        .filter_map(|r| {
            Some((
                r[0].as_str()?.to_string(),
                r[1].as_str()?.to_string(),
                r[2].clone(),
            ))
        })
        .collect())
}

/// The wiki's pages: (name, modified).
async fn pages(app: &App, channel: &str) -> ApiResult<Vec<(String, Value)>> {
    let dir = wiki_dir(channel);
    let mut out: Vec<(String, Value)> = files_under(app, &dir)
        .await?
        .into_iter()
        .filter(|(_, folder, _)| *folder == dir)
        .filter_map(|(path, _, modified)| {
            page_of(&path)
                .filter(|(c, _)| *c == channel)
                .map(|(_, p)| (p.to_string(), modified))
        })
        .collect();
    out.sort_by(|a, b| by_name(&a.0, &b.0));
    Ok(out)
}

/// Kept histories: page name → the version numbers kept, and whether `history.md` is there.
async fn histories(app: &App, channel: &str) -> ApiResult<Vec<(String, Vec<u32>, bool)>> {
    let root = versions_root(channel);
    let mut out: Vec<(String, Vec<u32>, bool)> = vec![];
    for (path, folder, _) in files_under(app, &root).await? {
        let Some(page) = folder.strip_prefix(&format!("{root}/")) else {
            continue;
        };
        if page.contains('/') {
            continue;
        }
        let file = &path[folder.len() + 1..];
        let i = match out.iter().position(|h| h.0 == page) {
            Some(i) => i,
            None => {
                out.push((page.to_string(), vec![], false));
                out.len() - 1
            }
        };
        if file == "history.md" {
            out[i].2 = true;
        } else if let Some(n) = file
            .strip_prefix('v')
            .and_then(|f| f.strip_suffix(".md"))
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|n| *n > 0)
        {
            out[i].1.push(n);
        }
    }
    for h in &mut out {
        h.1.sort_unstable();
    }
    Ok(out)
}

/// A page's kept versions and whether it has a history file, by its exact name.
async fn history_of(app: &App, channel: &str, page: &str) -> ApiResult<(Vec<u32>, bool)> {
    let dir = versions_dir(channel, page);
    let mut versions = vec![];
    let mut has = false;
    for (path, folder, _) in files_under(app, &dir).await? {
        if folder != dir {
            continue;
        }
        let file = &path[dir.len() + 1..];
        if file == "history.md" {
            has = true;
        } else if let Some(n) = file
            .strip_prefix('v')
            .and_then(|f| f.strip_suffix(".md"))
            .and_then(|n| n.parse::<u32>().ok())
            .filter(|n| *n > 0)
        {
            versions.push(n);
        }
    }
    versions.sort_unstable();
    Ok((versions, has))
}

/// The page's file now: `content` (the whole file), `body`, `revision`. None: no such page.
async fn read_page(app: &App, channel: &str, page: &str) -> ApiResult<Option<Value>> {
    let path = page_path(channel, page);
    let mut n = match app
        .db
        .call("read_note", json!({ "path": path, "part": "all" }))
        .await
    {
        Ok(n) => n,
        Err(e) if e.kind() == "not_found" => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    let body_line = n["body_line"].as_u64().unwrap_or(1).max(1) as usize;
    let body: String = n["content"]
        .as_str()
        .unwrap_or_default()
        .split_inclusive('\n')
        .skip(body_line - 1)
        .collect();
    n["body"] = json!(body);
    Ok(Some(n))
}

/// A page as clients get it: its whole file as `text`, the body rendered.
fn page_json(app: &App, channel: &str, page: &str, n: &Value, versions: &[u32]) -> Value {
    json!({
        "channel": channel,
        "name": page,
        "path": page_path(channel, page),
        "revision": n["revision"],
        "text": n["content"],
        "html": app.render(n["body"].as_str().unwrap_or_default(), &wiki_dir(channel)),
        "version": versions.last().copied().unwrap_or(0) + 1,
    })
}

fn line(by: &str, what: &str) -> String {
    format!("- {} · {by} · {what}", now())
}

/// One line of `history.md`, for clients: `{at, by, what}`.
fn parse_line(l: &str) -> Option<Value> {
    let mut parts = l.strip_prefix("- ")?.splitn(3, " · ");
    let (at, by, what) = (parts.next()?, parts.next()?, parts.next()?);
    Some(json!({ "at": at, "by": by, "what": what }))
}

/// `retitled "A" to "B"` → (A, B). Page names have no `"`.
fn retitled(what: &str) -> Option<(&str, &str)> {
    let rest = what.strip_prefix("retitled \"")?;
    let (from, to) = rest.split_once("\" to \"")?;
    Some((from, to.strip_suffix('"')?))
}

fn retitled_to(what: &str) -> Option<&str> {
    retitled(what).map(|(_, to)| to)
}

/// `s` as one shell word, for an administrator to paste: single-quoted, each `'` in it as
/// `'\''`. Page names may have `'`, `$`, `;` and spaces: a name must never end the quoting.
fn shell_word(s: &str) -> String {
    format!("'{}'", s.replace('\'', r"'\''"))
}

/// The names a page had before, from its `history.md`: for `sideband-purge`, since backups
/// made before a retitle hold the page under its name then.
fn earlier_titles(history: &str, page: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    for l in history.lines().filter_map(parse_line) {
        let Some((from, to)) = l["what"].as_str().and_then(retitled) else {
            continue;
        };
        for name in [from, to] {
            if name != page && !out.iter().any(|n| n == name) {
                out.push(name.to_string());
            }
        }
    }
    out
}

/// A note with its body; None if there is none.
async fn read_body(app: &App, path: &str) -> ApiResult<Option<Value>> {
    match app
        .db
        .call("read_note", json!({ "path": path, "part": "body" }))
        .await
    {
        Ok(n) => Ok(Some(n)),
        Err(e) if e.kind() == "not_found" => Ok(None),
        Err(e) => Err(e.into()),
    }
}

/// The step that adds `text` as a line of a page's history, making the file if it's missing.
async fn history_step(
    app: &App,
    channel: &str,
    page: &str,
    has: bool,
    text: &str,
) -> ApiResult<Value> {
    let path = history_path(channel, page);
    if has && let Some(n) = app.db.read_note(&path).await? {
        return Ok(json!({ "op": "edit_body", "path": path,
                          "expected_revision": n["revision"],
                          "edits": [{ "op": "append", "text": text }] }));
    }
    Ok(json!({ "op": "create_note", "path": path,
               "properties": { "type": HISTORY },
               "body": format!("{text}\n") }))
}

/// Steps in one `batch`, recorded as Sideband's own; deleted files leave the link index.
/// `Ok(None)`: a file changed meanwhile, nothing was written.
async fn commit(app: &App, paths: &[&str], steps: Value) -> ApiResult<Option<Value>> {
    let r = write_batch(app, paths, steps).await?;
    if let Some(r) = &r {
        let mut files = app.files.write().unwrap();
        for f in r["files"].as_array().into_iter().flatten() {
            if f["revision"].is_null()
                && let Some(p) = f["path"].as_str()
            {
                files.remove(p);
            }
        }
    }
    Ok(r)
}

fn changed(current: Value) -> ApiError {
    ApiError::new(
        409,
        "page_changed",
        "the page changed since you opened it; nothing was saved",
    )
    .with(json!({ "current": current }))
}

fn no_page() -> ApiError {
    ApiError::not_found("no such page")
}

fn readable(app: &App, channel: &str) -> ApiResult<()> {
    if app.has_channel(channel) {
        Ok(())
    } else {
        Err(ApiError::not_found("no such channel"))
    }
}

/// The wiki's pages, `Home` first, and pages deleted with their history kept.
pub async fn list(app: &App, channel: &str) -> ApiResult<Value> {
    readable(app, channel)?;
    if app.open_channel(channel).is_ok() {
        finish_retitles(app, channel).await;
    }
    let pages = pages(app, channel).await?;
    let deleted: Vec<String> = histories(app, channel)
        .await?
        .into_iter()
        .filter(|h| !pages.iter().any(|p| p.0 == h.0))
        .map(|h| h.0)
        .collect();
    let list: Vec<Value> = pages
        .iter()
        .map(|(name, modified)| json!({ "name": name, "modified": modified }))
        .collect();
    Ok(json!({
        "channel": channel,
        "home": pages.iter().any(|p| p.0 == HOME),
        "pages": list,
        "deleted": deleted,
    }))
}

/// A retitle cut short (D26): the page moved, its history says so, but the versions folder
/// stayed under the old name. Moved now, if nothing else took the new name meanwhile.
async fn finish_retitles(app: &App, channel: &str) {
    let result: ApiResult<()> = async {
        let pages = pages(app, channel).await?;
        let hist = histories(app, channel).await?;
        for (old, _, has) in &hist {
            if !has || pages.iter().any(|p| p.0 == *old) {
                continue;
            }
            let Some(n) = read_body(app, &history_path(channel, old)).await? else {
                continue;
            };
            let body = n["body"].as_str().unwrap_or_default();
            let Some(to) = body
                .lines()
                .rev()
                .find(|l| !l.trim().is_empty())
                .and_then(parse_line)
                .and_then(|l| retitled_to(l["what"].as_str()?).map(String::from))
            else {
                continue;
            };
            if pages.iter().any(|p| p.0 == to) && !hist.iter().any(|h| h.0 == to) {
                let _guard = lock(app, channel).lock_owned().await;
                app.db
                    .write(
                        "move_note",
                        json!({ "path": versions_dir(channel, old),
                                "new_path": versions_dir(channel, &to) }),
                    )
                    .await?;
                tracing::info!("wiki {channel}: finished retitling {old:?} to {to:?}");
            }
        }
        Ok(())
    }
    .await;
    if let Err(e) = result {
        tracing::warn!("wiki {channel}: finishing retitles: {}", e.message);
    }
}

/// One page, its whole file as `text`, its body rendered.
pub async fn get(app: &App, channel: &str, page: &str) -> ApiResult<Value> {
    readable(app, channel)?;
    one_page(page)?;
    let n = read_page(app, channel, page).await?.ok_or_else(no_page)?;
    let (versions, _) = history_of(app, channel, page).await?;
    Ok(page_json(app, channel, page, &n, &versions))
}

/// A page's history: its kept versions and the lines of `history.md`, newest first. For a page
/// deleted with its history kept, too.
pub async fn history(app: &App, channel: &str, page: &str) -> ApiResult<Value> {
    readable(app, channel)?;
    one_page(page)?;
    let (versions, has) = history_of(app, channel, page).await?;
    let exists = read_page(app, channel, page).await?.is_some();
    if !exists && versions.is_empty() && !has {
        return Err(no_page());
    }
    let mut lines: Vec<Value> = vec![];
    if has && let Some(n) = read_body(app, &history_path(channel, page)).await? {
        lines = n["body"]
            .as_str()
            .unwrap_or_default()
            .lines()
            .filter_map(parse_line)
            .collect();
        lines.reverse();
    }
    let kept: Vec<Value> = versions
        .iter()
        .rev()
        .map(
            |n| json!({ "version": n, "path": format!("{}/v{n}.md", versions_dir(channel, page)) }),
        )
        .collect();
    Ok(json!({ "channel": channel, "name": page, "exists": exists,
               "versions": kept, "history": lines }))
}

/// One kept version of a page.
pub async fn version(app: &App, channel: &str, page: &str, n: u32) -> ApiResult<Value> {
    readable(app, channel)?;
    one_page(page)?;
    let path = format!("{}/v{n}.md", versions_dir(channel, page));
    let v = app
        .db
        .call("read_note", json!({ "path": path, "part": "all" }))
        .await
        .map_err(|e| match e.kind() {
            "not_found" => ApiError::not_found("no such version"),
            _ => e.into(),
        })?;
    let body_line = v["body_line"].as_u64().unwrap_or(1).max(1) as usize;
    let body: String = v["content"]
        .as_str()
        .unwrap_or_default()
        .split_inclusive('\n')
        .skip(body_line - 1)
        .collect();
    Ok(
        json!({ "channel": channel, "name": page, "version": n, "path": path,
               "text": v["content"], "html": app.render(&body, &wiki_dir(channel)) }),
    )
}

/// The notes that link to a page (the page's own versions left out), for the warning before a
/// delete.
pub async fn links(app: &App, channel: &str, page: &str) -> ApiResult<Value> {
    readable(app, channel)?;
    one_page(page)?;
    let path = page_path(channel, page);
    let r = app
        .db
        .query(
            "SELECT DISTINCT path FROM links WHERE resolved = :p ORDER BY path",
            json!({ "p": path }),
        )
        .await?;
    let skip = format!("{}/", versions_root(channel));
    let from: Vec<&str> = r["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r[0].as_str())
        .filter(|p| *p != path && !p.starts_with(&skip))
        .collect();
    Ok(json!({ "channel": channel, "name": page, "linked_from": from }))
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PageInput {
    /// The whole page, frontmatter included if it has any.
    pub text: String,
    /// The page's revision as its editor last saw it; `null` to make a new page.
    pub revision: Option<String>,
}

/// Make a page, or save one at the revision its editor saw.
pub async fn put(
    app: &App,
    m: &Member,
    channel: &str,
    page: &str,
    i: PageInput,
) -> ApiResult<Value> {
    app.open_channel(channel)?;
    one_page(page)?;
    if i.text.len() > app.cfg.limits.max_body_bytes {
        return Err(ApiError::new(
            413,
            "too_large",
            format!("a page is at most {} bytes", app.cfg.limits.max_body_bytes),
        ));
    }
    let mut text = i.text;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let _guard = lock(app, channel).lock_owned().await;
    let current = read_page(app, channel, page).await?;
    let path = page_path(channel, page);

    let Some(revision) = i.revision else {
        // A new page.
        if let Some(n) = &current {
            let (versions, _) = history_of(app, channel, page).await?;
            return Err(
                ApiError::new(409, "page_exists", "there is a page of that name")
                    .with(json!({ "current": page_json(app, channel, page, n, &versions) })),
            );
        }
        check_page(page).map_err(|e| ApiError::bad(e.to_string()))?;
        if let Some((other, _)) = pages(app, channel)
            .await?
            .into_iter()
            .find(|(p, _)| same_name(p, page))
        {
            return Err(ApiError::new(
                409,
                "name_taken",
                format!("there is a page {other:?}; names differ by more than case"),
            ));
        }
        if let Some((other, _, _)) = histories(app, channel)
            .await?
            .into_iter()
            .find(|h| same_name(&h.0, page) && h.0 != page)
        {
            return Err(ApiError::new(
                409,
                "name_taken",
                format!("a deleted page {other:?} kept its history; use that name to continue it"),
            ));
        }
        app.allow(&m.handle, "wiki", app.cfg.limits.wiki_edits_per_minute)?;
        let (versions, has) = history_of(app, channel, page).await?;
        let v = versions.last().copied().unwrap_or(0) + 1;
        let hist = history_step(
            app,
            channel,
            page,
            has,
            &line(&m.handle, &format!("saved v{v}")),
        )
        .await?;
        let hpath = history_path(channel, page);
        let steps = json!([{ "op": "create_note", "path": path, "body": text }, hist]);
        if commit(app, &[&path, &hpath], steps).await?.is_none() {
            return Err(ApiError::new(
                409,
                "page_exists",
                "the page was made meanwhile; open it",
            ));
        }
        return saved(app, m, channel, page, true).await;
    };

    let Some(n) = current else {
        return Err(ApiError::new(
            409,
            "page_gone",
            "the page was deleted or retitled since you opened it; nothing was saved",
        ));
    };
    let (versions, has) = history_of(app, channel, page).await?;
    if n["revision"].as_str() != Some(revision.as_str()) {
        return Err(changed(page_json(app, channel, page, &n, &versions)));
    }
    if n["content"].as_str() == Some(text.as_str()) {
        let mut out = page_json(app, channel, page, &n, &versions);
        out["changed"] = json!(false);
        return Ok(out);
    }
    app.allow(&m.handle, "wiki", app.cfg.limits.wiki_edits_per_minute)?;
    // The page as it is: kept as version `v`; the save is `v + 1`.
    let v = versions.last().copied().unwrap_or(0) + 1;
    let vpath = format!("{}/v{v}.md", versions_dir(channel, page));
    let hpath = history_path(channel, page);
    let hist = history_step(
        app,
        channel,
        page,
        has,
        &line(&m.handle, &format!("saved v{}", v + 1)),
    )
    .await?;
    let steps = json!([
        { "op": "create_note", "path": vpath, "body": n["content"] },
        { "op": "replace_note", "path": path, "content": text, "expected_revision": revision },
        hist,
    ]);
    if commit(app, &[&vpath, &path, &hpath], steps)
        .await?
        .is_none()
    {
        let n = read_page(app, channel, page).await?;
        return Err(match n {
            Some(n) => changed(page_json(app, channel, page, &n, &versions)),
            None => ApiError::new(409, "page_gone", "the page was deleted meanwhile"),
        });
    }
    saved(app, m, channel, page, true).await
}

async fn saved(app: &App, m: &Member, channel: &str, page: &str, did: bool) -> ApiResult<Value> {
    app.emit(Event::Wiki {
        channel: channel.into(),
        page: page.into(),
        action: "saved".into(),
        to: None,
    });
    tracing::debug!("{} saved wiki page {page:?} in {channel}", m.handle);
    let mut out = get(app, channel, page).await?;
    out["changed"] = json!(did);
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RetitleInput {
    pub to: String,
    pub revision: String,
}

/// Give a page another name: VaultDB moves it and rewrites every link to it, then the history
/// says so and its versions follow.
pub async fn retitle(
    app: &App,
    m: &Member,
    channel: &str,
    page: &str,
    i: RetitleInput,
) -> ApiResult<Value> {
    app.open_channel(channel)?;
    one_page(page)?;
    let to = i.to;
    if same_name(page, HOME) {
        return Err(ApiError::bad("Home can't be retitled"));
    }
    if same_name(&to, HOME) {
        return Err(ApiError::bad(
            "Home is the wiki's entry page; choose another name",
        ));
    }
    check_page(&to).map_err(|e| ApiError::bad(e.to_string()))?;
    if to == page {
        return Err(ApiError::bad("that is the page's name already"));
    }
    let _guard = lock(app, channel).lock_owned().await;
    let (versions, has) = history_of(app, channel, page).await?;
    let Some(n) = read_page(app, channel, page).await? else {
        return Err(no_page());
    };
    if n["revision"].as_str() != Some(i.revision.as_str()) {
        return Err(changed(page_json(app, channel, page, &n, &versions)));
    }
    if let Some((other, _)) = pages(app, channel)
        .await?
        .into_iter()
        .find(|(p, _)| same_name(p, &to) && p != page)
    {
        return Err(ApiError::new(
            409,
            "name_taken",
            format!("there is a page {other:?}"),
        ));
    }
    if let Some((other, _, _)) = histories(app, channel)
        .await?
        .into_iter()
        .find(|h| same_name(&h.0, &to) && h.0 != page)
    {
        return Err(ApiError::new(
            409,
            "name_taken",
            format!("a deleted page {other:?} kept its history under that name"),
        ));
    }
    app.allow(&m.handle, "wiki", app.cfg.limits.wiki_edits_per_minute)?;

    // The notes whose links VaultDB will rewrite, marked as Sideband's writes beforehand, so
    // the follower doesn't flag a post whose link changed as edited outside Sideband.
    let old_path = page_path(channel, page);
    let new_path = page_path(channel, &to);
    let r = app
        .db
        .query(
            "SELECT DISTINCT path FROM links WHERE resolved = :p ORDER BY path",
            json!({ "p": old_path }),
        )
        .await?;
    let linking: Vec<String> = r["rows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| r[0].as_str().map(String::from))
        .filter(|p| *p != old_path)
        .collect();
    let at = now();
    app.st.write_in_flight(&new_path, &at)?;
    for p in &linking {
        app.st.write_in_flight(p, &at)?;
    }
    let moved = app
        .db
        .write(
            "move_note",
            json!({ "path": old_path, "new_path": new_path, "expected_revision": i.revision }),
        )
        .await;
    let r = match moved {
        Ok(r) => r,
        Err(e) => {
            if e.definitely_not_applied() {
                app.st.write_abandoned(&new_path)?;
                for p in &linking {
                    app.st.write_abandoned(p)?;
                }
            }
            if e.kind() == "conflict" {
                return Err(ApiError::new(
                    409,
                    "page_changed",
                    "the page changed since you opened it; nothing was retitled",
                ));
            }
            return Err(e.into());
        }
    };
    app.st
        .write_done(&new_path, r["revision"].as_str().unwrap_or_default())?;
    let mut updated: Vec<String> = vec![];
    for u in r["updated_notes"].as_array().into_iter().flatten() {
        if let (Some(p), Some(rev)) = (u["path"].as_str(), u["revision"].as_str()) {
            if linking.iter().any(|l| l == p) {
                app.st.write_done(p, rev)?;
            } else {
                app.st.own_write(p, rev, &at)?;
            }
            updated.push(p.to_string());
        }
    }
    for p in linking.iter().filter(|p| !updated.contains(p)) {
        app.st.write_abandoned(p)?;
    }
    {
        let mut files = app.files.write().unwrap();
        files.remove(&old_path);
        files.insert(new_path.clone());
    }

    // The history says so, then follows the page. Cut short here, `finish_retitles` ends it.
    let what = format!("retitled \"{page}\" to \"{to}\"");
    let hpath = history_path(channel, page);
    let hist = history_step(app, channel, page, has, &line(&m.handle, &what)).await?;
    let mut warning: Option<String> = None;
    match commit(app, &[&hpath], json!([hist])).await {
        Ok(Some(_)) => {
            if let Err(e) = app
                .db
                .write(
                    "move_note",
                    json!({ "path": versions_dir(channel, page),
                            "new_path": versions_dir(channel, &to) }),
                )
                .await
            {
                tracing::warn!("wiki {channel}: moving the versions of {page:?} to {to:?}: {e}");
                warning = Some("the page's history will follow it shortly".into());
            }
        }
        r => {
            let why = match r {
                Err(e) => e.message,
                _ => "it changed meanwhile".into(),
            };
            tracing::warn!(
                "wiki {channel}: the history of {page:?} doesn't say it was retitled to {to:?}: {why}"
            );
            warning = Some("the page's history stayed under its old name".into());
        }
    }
    app.emit(Event::Wiki {
        channel: channel.into(),
        page: page.into(),
        action: "retitled".into(),
        to: Some(to.clone()),
    });
    let mut out = get(app, channel, &to).await?;
    out["from"] = json!(page);
    out["updated_notes"] = json!(updated);
    out["warning"] = json!(warning);
    Ok(out)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteInput {
    pub revision: String,
    /// `keep` (the default): its last text stays as a version; `erase`: page and versions
    /// deleted for good.
    #[serde(default)]
    pub history: Option<History>,
}

/// Delete a page, in archived channels too: what must not stay must go wherever it is.
pub async fn delete(
    app: &App,
    m: &Member,
    channel: &str,
    page: &str,
    i: DeleteInput,
) -> ApiResult<Value> {
    readable(app, channel)?;
    one_page(page)?;
    let history = i.history.unwrap_or(History::Keep);
    let _guard = lock(app, channel).lock_owned().await;
    let (versions, has) = history_of(app, channel, page).await?;
    let Some(n) = read_page(app, channel, page).await? else {
        return Err(no_page());
    };
    if n["revision"].as_str() != Some(i.revision.as_str()) {
        return Err(changed(page_json(app, channel, page, &n, &versions)));
    }
    app.allow(&m.handle, "wiki", app.cfg.limits.wiki_edits_per_minute)?;
    let path = page_path(channel, page);
    let delete_page = json!({ "op": "delete_note", "path": path, "expected_revision": i.revision,
                "permanent": true });
    let done = match history {
        History::Keep => {
            let v = versions.last().copied().unwrap_or(0) + 1;
            let vpath = format!("{}/v{v}.md", versions_dir(channel, page));
            let hpath = history_path(channel, page);
            let hist = history_step(
                app,
                channel,
                page,
                has,
                &line(&m.handle, &format!("deleted, v{v} kept")),
            )
            .await?;
            let steps = json!([
                { "op": "create_note", "path": vpath, "body": n["content"] },
                delete_page,
                hist,
            ]);
            commit(app, &[&vpath, &path, &hpath], steps).await?
        }
        History::Erase => {
            let dir = versions_dir(channel, page);
            let mut titles = vec![page.to_string()];
            if has && let Some(h) = read_body(app, &history_path(channel, page)).await? {
                titles.extend(earlier_titles(h["body"].as_str().unwrap_or_default(), page));
            }
            let kept: Vec<String> = files_under(app, &dir)
                .await?
                .into_iter()
                .filter(|(_, folder, _)| *folder == dir)
                .map(|(p, _, _)| p)
                .collect();
            let mut steps = vec![delete_page];
            steps.extend(
                kept.iter()
                    .map(|p| json!({ "op": "delete_note", "path": p, "permanent": true })),
            );
            let mut paths: Vec<&str> = vec![&path];
            paths.extend(kept.iter().map(String::as_str));
            let r = commit(app, &paths, json!(steps)).await?;
            if r.is_some() {
                crate::removals::drop_if_empty(app, &dir).await;
                // The log names where, never the text: an administrator purges copies, under
                // every name the page had (backups made before a retitle hold the old one).
                let targets: Vec<String> = titles
                    .iter()
                    .map(|t| shell_word(&format!("{channel}/Wiki/{t}")))
                    .collect();
                tracing::info!(
                    "{} deleted wiki page {page:?} in {channel} and its versions for good \
                     (sideband-purge: {})",
                    m.handle,
                    targets.join(" ")
                );
            }
            r
        }
    };
    if done.is_none() {
        let n = read_page(app, channel, page).await?;
        return Err(match n {
            Some(n) => changed(page_json(app, channel, page, &n, &versions)),
            None => ApiError::new(409, "page_gone", "the page was deleted meanwhile"),
        });
    }
    app.emit(Event::Wiki {
        channel: channel.into(),
        page: page.into(),
        action: "deleted".into(),
        to: None,
    });
    Ok(json!({ "channel": channel, "name": page, "deleted": true,
               "kept": history == History::Keep }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pages_from_paths() {
        assert_eq!(
            page_of("Channels/lab/Wiki/Opening hours.md"),
            Some(("lab", "Opening hours"))
        );
        assert_eq!(page_of("Channels/lab/Wiki/Sub/x.md"), None);
        assert_eq!(page_of("Channels/lab/Wiki/.hidden.md"), None);
        assert_eq!(page_of("Channels/lab/Wiki Versions/Home/v1.md"), None);
        assert_eq!(page_of("Channels/lab/Wiki/photo.png"), None);
    }

    #[test]
    fn request_names_stay_in_the_wiki() {
        for bad in [
            "",
            "../Scratchpad/arturo",
            "Sub/x",
            "a\\b",
            ".hidden",
            "..",
            "a\nb",
        ] {
            assert!(one_page(bad).is_err(), "{bad:?}");
        }
        for ok in ["Home", "Q#A (from Obsidian)", "a:b"] {
            assert!(one_page(ok).is_ok(), "{ok:?}");
        }
    }

    #[test]
    fn history_lines() {
        let l =
            parse_line("- 2026-12-19T10:00:00Z · ana · retitled \"Old\" to \"New one\"").unwrap();
        let h = "- 2026-12-19T10:00:00Z · ana · saved v1\n\
                 - 2026-12-19T10:01:00Z · ana · retitled \"Old\" to \"Middle\"\n\
                 - 2026-12-19T10:02:00Z · bo · retitled \"Middle\" to \"Now\"\n";
        assert_eq!(earlier_titles(h, "Now"), ["Old", "Middle"]);
        assert_eq!(shell_word("general/Wiki/Plaza"), "'general/Wiki/Plaza'");
        assert_eq!(
            shell_word("g/Wiki/x'; rm ~; '"),
            r"'g/Wiki/x'\''; rm ~; '\'''"
        );
        assert_eq!(l["by"], "ana");
        assert_eq!(retitled_to(l["what"].as_str().unwrap()), Some("New one"));
        assert_eq!(retitled_to("saved v2"), None);
        assert!(parse_line("not a line").is_none());
    }

    #[test]
    fn home_comes_first() {
        let mut v = vec!["beta", "Alpha", "Home", "alpha 2"];
        v.sort_by(|a, b| by_name(a, b));
        assert_eq!(v, ["Home", "Alpha", "alpha 2", "beta"]);
    }
}

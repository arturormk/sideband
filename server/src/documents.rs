//! A channel's documents (D22): chains of post attachments.
//!
//! Every version of a document is an attachment of a post. A post that publishes a new version
//! lists `replaces: [{file, previous}]` (wikilinks by full path): `file` is its own attachment,
//! `previous` the version it replaces, which must be the document's current version when the
//! post is published (under the channel's lock). Sideband never edits a document.
//!
//! The chain lives in posts' frontmatter. This index is a cache of it, built from the vault at
//! startup (and on a `changes` reset) and kept current as posts are published, edited, deleted
//! or lose attachments. A document's channel is the channel of the post that carries its
//! current version, so a move (D14) needs nothing here.

use std::collections::{HashMap, HashSet};

use chrono::{DateTime, Utc};
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App};
use crate::names;
use crate::posts::{file_kind, link_path};
use crate::render::encode_path;

/// One version: an attachment of post `post`, or one listed by `replaces` and since deleted.
#[derive(Debug, Clone)]
pub struct Version {
    pub path: String,
    pub post: String,
    pub previous: Option<String>,
    /// Still listed by its post: false once deleted for good (D19, D20).
    pub present: bool,
    pub published: String,
    pub author: String,
    pub summary: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Default)]
pub struct Index {
    versions: HashMap<String, Version>,
    by_post: HashMap<String, Vec<String>>,
    /// Version path → the versions that name it as `previous` (one, unless forked outside
    /// Sideband).
    next: HashMap<String, Vec<String>>,
}

/// A list property: an array as `read_note` gives it, or JSON text as `query` gives it.
fn as_list(v: &Value) -> Vec<Value> {
    match v {
        Value::Array(a) => a.clone(),
        Value::String(s) => match serde_json::from_str::<Value>(s) {
            Ok(Value::Array(a)) => a,
            _ => vec![],
        },
        _ => vec![],
    }
}

fn as_map(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
        v => v.clone(),
    }
}

/// `replaces` of a post's properties: (file, previous) pairs, the file in the post's own
/// folder.
pub fn replaces_of(id: &str, props: &Value) -> Vec<(String, String)> {
    as_list(&props["replaces"])
        .iter()
        .map(as_map)
        .filter_map(|r| Some((link_path(&r["file"])?, link_path(&r["previous"])?)))
        .filter(|(f, p)| crate::removals::own_file(id, f) && names::safe_vault_path(p) && f != p)
        .collect()
}

pub fn name_of(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// The post a version is filed under: `…/<post id>/<name>`.
fn post_of(path: &str) -> String {
    path.rsplit('/').nth(1).unwrap_or_default().to_string()
}

impl Index {
    /// Index post `id`'s attachments and replacements from its properties, replacing what was
    /// indexed for it before.
    pub fn set_post(&mut self, id: &str, props: &Value) {
        self.remove_post(id);
        let attachments: Vec<String> = as_list(&props["attachments"])
            .iter()
            .filter_map(link_path)
            .filter(|p| names::safe_vault_path(p))
            .collect();
        let replaces = replaces_of(id, props);
        let text = |k: &str| props[k].as_str().map(str::to_string);
        let tags: Vec<String> = as_list(&props["tags"])
            .iter()
            .filter_map(|t| t.as_str().map(str::to_string))
            .collect();
        let mut paths: Vec<String> = attachments.clone();
        for (f, _) in &replaces {
            if !paths.contains(f) {
                paths.push(f.clone());
            }
        }
        for path in &paths {
            let previous = replaces
                .iter()
                .find(|(f, _)| f == path)
                .map(|(_, p)| p.clone());
            if let Some(p) = &previous {
                self.next.entry(p.clone()).or_default().push(path.clone());
            }
            self.versions.insert(
                path.clone(),
                Version {
                    path: path.clone(),
                    post: id.to_string(),
                    previous,
                    present: attachments.contains(path),
                    published: text("published").unwrap_or_default(),
                    author: text("author").unwrap_or_default(),
                    summary: text("summary"),
                    tags: tags.clone(),
                },
            );
        }
        if !paths.is_empty() {
            self.by_post.insert(id.to_string(), paths);
        }
    }

    pub fn remove_post(&mut self, id: &str) {
        for path in self.by_post.remove(id).unwrap_or_default() {
            if let Some(v) = self.versions.remove(&path)
                && let Some(p) = v.previous
                && let Some(n) = self.next.get_mut(&p)
            {
                n.retain(|x| x != &path);
                if n.is_empty() {
                    self.next.remove(&p);
                }
            }
        }
    }

    pub fn version(&self, path: &str) -> Option<&Version> {
        self.versions.get(path)
    }

    /// Is `path` known as a version, present, removed, or named only as a `previous`?
    pub fn knows(&self, path: &str) -> bool {
        self.versions.contains_key(path) || self.next.contains_key(path)
    }

    /// The version that replaced `path`: the latest published, if it was forked outside
    /// Sideband.
    fn successor(&self, path: &str) -> Option<&str> {
        self.next
            .get(path)?
            .iter()
            .filter_map(|p| self.versions.get(p))
            .max_by(|a, b| (&a.published, &a.path).cmp(&(&b.published, &b.path)))
            .map(|v| v.path.as_str())
    }

    /// The first version of the document `path` belongs to.
    fn root_of(&self, path: &str) -> String {
        let mut cur = path.to_string();
        let mut seen = HashSet::new();
        while seen.insert(cur.clone()) {
            let Some(p) = self.versions.get(&cur).and_then(|v| v.previous.clone()) else {
                break;
            };
            // The losing side of a fork is a document of its own.
            if self.successor(&p) != Some(cur.as_str()) {
                break;
            }
            cur = p;
        }
        cur
    }

    /// The versions of the document `path` belongs to, oldest first; the last is current.
    pub fn chain(&self, path: &str) -> Vec<String> {
        let mut out = vec![self.root_of(path)];
        let mut seen: HashSet<String> = out.iter().cloned().collect();
        while let Some(s) = self.successor(out.last().unwrap()) {
            if !seen.insert(s.to_string()) {
                break;
            }
            out.push(s.to_string());
        }
        out
    }

    /// Every document, by its versions.
    pub fn documents(&self) -> Vec<Vec<String>> {
        let mut roots: Vec<String> = self
            .versions
            .keys()
            .map(|p| self.root_of(p))
            .collect::<HashSet<_>>()
            .into_iter()
            .collect();
        roots.sort();
        roots.iter().map(|r| self.chain(r)).collect()
    }
}

/// Build the index from the posts in the vault.
pub async fn load(app: &App) -> anyhow::Result<usize> {
    let rows = app
        .db
        .query_all(
            "SELECT path, id, attachments, replaces, published, author, summary, tags
             FROM documents
             WHERE type = 'sideband-post' AND (attachments IS NOT NULL OR replaces IS NOT NULL)
               AND path > :after ORDER BY path",
            json!({}),
        )
        .await?;
    let mut idx = Index::default();
    for r in rows {
        let (Some(path), Some(id)) = (r[0].as_str(), r[1].as_str()) else {
            continue;
        };
        // Only posts of the sequence log, in their place.
        if app.st.post_by_id(id)?.is_none_or(|e| e.path != path) {
            continue;
        }
        let props = json!({ "attachments": r[2], "replaces": r[3], "published": r[4],
                            "author": r[5], "summary": r[6], "tags": r[7] });
        idx.set_post(id, &props);
    }
    let n = idx.documents().len();
    *app.docs.write().unwrap() = idx;
    Ok(n)
}

/// Index post `id` again from its file (after an edit, a deletion, a removed attachment, or a
/// change outside Sideband). Failures are logged: the index is only a cache.
pub async fn refresh(app: &App, id: &str) {
    let Ok(Some(e)) = app.st.post_by_id(id) else {
        return;
    };
    match app.db.read_note(&e.path).await {
        Ok(Some(n)) if n["properties"]["id"].as_str() == Some(id) => {
            app.docs.write().unwrap().set_post(id, &n["properties"]);
        }
        Ok(_) => app.docs.write().unwrap().remove_post(id),
        Err(err) => tracing::warn!("indexing the documents of post {id}: {err}"),
    }
}

/// A post file changed outside Sideband (an administrator's action, D22(7)): index what it
/// says now.
pub async fn refresh_path(app: &App, path: &str) {
    match app.db.read_note(path).await {
        Ok(Some(n)) if n["properties"]["type"].as_str() == Some("sideband-post") => {
            if let Some(id) = n["properties"]["id"].as_str()
                && app
                    .st
                    .post_by_id(id)
                    .ok()
                    .flatten()
                    .is_some_and(|e| e.path == path)
            {
                app.docs.write().unwrap().set_post(id, &n["properties"]);
            }
        }
        Ok(_) => {}
        Err(err) => tracing::warn!("indexing the documents of {path}: {err}"),
    }
}

// --- publishing ----------------------------------------------------------------

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReplaceInput {
    /// The name of one of the post's own attachments: the new version.
    pub file: String,
    /// The path of the version it replaces, which must be its document's current version.
    pub previous: String,
}

/// Check a post's replacements against the index, with the channel's lock held. `files`: the
/// post's attachments, (name, path). Returns (file path, previous path) pairs.
pub fn check_replaces(
    app: &App,
    channel: &str,
    files: &[(String, String)],
    input: &[ReplaceInput],
) -> ApiResult<Vec<(String, String)>> {
    if input.len() > 20 {
        return Err(ApiError::bad("at most 20 replacements per post"));
    }
    let idx = app.docs.read().unwrap();
    let mut out: Vec<(String, String)> = vec![];
    for r in input {
        // As given, or as the post's documents and uploads made the name safe.
        let safe = names::file_name(r.file.trim()).ok();
        let file = files
            .iter()
            .find(|(n, _)| {
                n.eq_ignore_ascii_case(r.file.trim())
                    || safe.as_ref().is_some_and(|s| {
                        n.eq_ignore_ascii_case(s) || n.eq_ignore_ascii_case(&format!("{s}.md"))
                    })
            })
            .map(|(_, p)| p.clone())
            .ok_or_else(|| {
                ApiError::bad(format!("replaces: the post has no attachment {:?}", r.file))
            })?;
        let previous = r.previous.trim();
        let previous = previous
            .strip_prefix("[[")
            .and_then(|s| s.strip_suffix("]]"))
            .unwrap_or(previous)
            .to_string();
        if !names::safe_vault_path(&previous) || !idx.knows(&previous) {
            return Err(ApiError::bad(format!(
                "replaces: {previous:?} is not a version of a document"
            )));
        }
        if out.iter().any(|(f, p)| *f == file || *p == previous) {
            return Err(ApiError::bad(
                "replaces: each file replaces one version, and each version is replaced once",
            ));
        }
        let chain = idx.chain(&previous);
        let current = chain.last().unwrap();
        if *current != previous {
            return Err(ApiError::new(
                409,
                "not_current",
                format!(
                    "{previous} is not the current version of its document; the current one is {current}"
                ),
            )
            .with(json!({ "current": version_json(app, &idx, current, chain.len()) })));
        }
        let doc_channel = idx
            .version(current)
            .and_then(|v| app.st.post_by_id(&v.post).ok().flatten())
            .map(|e| e.channel);
        if doc_channel.as_deref() != Some(channel) {
            return Err(ApiError::bad(format!(
                "replaces: the document is in channel {}; publish its new version there",
                doc_channel.unwrap_or_default()
            )));
        }
        out.push((file, previous));
    }
    Ok(out)
}

// --- reading -------------------------------------------------------------------

fn version_json(app: &App, idx: &Index, path: &str, n: usize) -> Value {
    let kind = file_kind(path);
    let v = idx.version(path);
    let post = v.map(|v| v.post.clone()).unwrap_or_else(|| post_of(path));
    let e = app.st.post_by_id(&post).ok().flatten();
    let present = v.is_some_and(|v| v.present);
    let mut j = json!({
        "version": n,
        "path": path,
        "name": name_of(path),
        "kind": kind,
        "removed": !present,
        "published": v.map(|v| v.published.clone()),
        "author": v.map(|v| v.author.clone()),
        "summary": v.and_then(|v| v.summary.clone()),
        "post": e.map(|e| json!({ "id": e.id, "channel": e.channel, "seq": e.seq })),
    });
    if present {
        j["url"] = json!(format!("/files/{}", encode_path(path)));
        if kind == "markdown" {
            j["view"] = json!(format!("/vault/{}", encode_path(path)));
        }
    }
    j
}

/// A document's channel: its current version's post's. None if that post isn't in the log.
fn channel_of(app: &App, idx: &Index, chain: &[String]) -> Option<String> {
    let v = idx.version(chain.last()?)?;
    app.st.post_by_id(&v.post).ok().flatten().map(|e| e.channel)
}

fn doc_json(app: &App, idx: &Index, chain: &[String], channel: &str, all: bool) -> Value {
    let current = chain.last().unwrap();
    let cur = idx.version(current);
    let mut tags: Vec<String> = vec![];
    let mut authors: Vec<String> = vec![];
    for v in chain.iter().filter_map(|p| idx.version(p)) {
        for t in &v.tags {
            if !tags.iter().any(|x| crate::names::same_tag(x, t)) {
                tags.push(t.clone());
            }
        }
        if !v.author.is_empty() && !authors.contains(&v.author) {
            authors.push(v.author.clone());
        }
    }
    let mut j = json!({
        "id": chain[0],
        "name": name_of(current),
        "kind": file_kind(current),
        "channel": channel,
        "created": idx.version(&chain[0]).map(|v| v.published.clone()),
        "updated": cur.map(|v| v.published.clone()),
        "updated_by": cur.map(|v| v.author.clone()),
        "summary": cur.and_then(|v| v.summary.clone()),
        "tags": tags,
        "authors": authors,
        "count": chain.len(),
        "current": version_json(app, idx, current, chain.len()),
    });
    if all {
        j["versions"] = json!(
            chain
                .iter()
                .enumerate()
                .map(|(i, p)| version_json(app, idx, p, i + 1))
                .collect::<Vec<_>>()
        );
    }
    j
}

/// For a post's attachment: the document it is a version of, and that document's current
/// version (None when it is the only version).
pub fn attachment_document(app: &App, path: &str) -> Option<Value> {
    let idx = app.docs.read().unwrap();
    idx.version(path)?;
    let chain = idx.chain(path);
    if chain.len() < 2 {
        return None;
    }
    let n = chain.iter().position(|p| p == path)? + 1;
    let current = chain.last().unwrap();
    Some(json!({
        "id": chain[0],
        "version": n,
        "count": chain.len(),
        "current": version_json(app, &idx, current, chain.len()),
    }))
}

/// For search: the document a version at `path` belongs to, as listed, with the number of that
/// version as its match; None unless it is a version still present, in `channel` if one is given.
pub fn of_version(app: &App, path: &str, channel: Option<&str>) -> Option<(String, Value)> {
    let idx = app.docs.read().unwrap();
    if !idx.version(path)?.present {
        return None;
    }
    let chain = idx.chain(path);
    let ch = channel_of(app, &idx, &chain)?;
    if channel.is_some_and(|c| c != ch) {
        return None;
    }
    let n = chain.iter().position(|p| p == path)? + 1;
    let mut j = doc_json(app, &idx, &chain, &ch, false);
    j["match"] = json!({ "path": path, "version": n });
    Some((chain[0].clone(), j))
}

/// For search: the present Markdown versions of `channel`'s documents.
pub fn markdown_in(app: &App, channel: &str) -> Vec<String> {
    let idx = app.docs.read().unwrap();
    let mut out = vec![];
    for chain in idx.documents() {
        if channel_of(app, &idx, &chain).as_deref() != Some(channel) {
            continue;
        }
        out.extend(
            chain.into_iter().filter(|p| {
                file_kind(p) == "markdown" && idx.version(p).is_some_and(|v| v.present)
            }),
        );
    }
    out
}

/// For search: documents with a present version whose file name contains every word (lower
/// case), each with the newest such version as its match, newest first.
pub fn by_name(app: &App, words: &[String], channel: Option<&str>) -> Vec<(String, Value)> {
    let idx = app.docs.read().unwrap();
    let mut out = vec![];
    for chain in idx.documents() {
        let Some(p) = chain.iter().rev().find(|p| {
            let name = name_of(p).to_lowercase();
            idx.version(p).is_some_and(|v| v.present)
                && words.iter().all(|w| name.contains(w.as_str()))
        }) else {
            continue;
        };
        let Some(ch) = channel_of(app, &idx, &chain) else {
            continue;
        };
        if channel.is_some_and(|c| c != ch) {
            continue;
        }
        let n = chain.iter().position(|x| x == p).unwrap() + 1;
        let mut j = doc_json(app, &idx, &chain, &ch, false);
        j["match"] = json!({ "path": p, "version": n, "name": true });
        out.push((chain[0].clone(), j));
    }
    out.sort_by(|a, b| b.1["updated"].as_str().cmp(&a.1["updated"].as_str()));
    out
}

#[derive(Debug, Default, Deserialize)]
pub struct ListQuery {
    pub channel: Option<String>,
    /// Text: VaultDB's ranked search over Markdown versions; other files by name.
    pub q: Option<String>,
    /// Documents with a version published in [from, to) (RFC 3339 times).
    pub from: Option<String>,
    pub to: Option<String>,
    /// Documents with a version by this participant.
    pub author: Option<String>,
    /// Documents with a version whose post has this tag.
    pub tag: Option<String>,
    /// `all`: search every version's text, not only the current one's.
    pub versions: Option<String>,
    pub limit: Option<usize>,
}

fn time(s: &str) -> Option<DateTime<Utc>> {
    DateTime::parse_from_rfc3339(s.trim())
        .ok()
        .map(|t| t.with_timezone(&Utc))
}

fn bound(v: &Option<String>, what: &str) -> ApiResult<Option<DateTime<Utc>>> {
    match v.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        None => Ok(None),
        Some(s) => time(s)
            .map(Some)
            .ok_or_else(|| ApiError::bad(format!("{what}: an RFC 3339 time"))),
    }
}

/// Documents, newest first, or by relevance to `q`; with `activity`, when every version of the
/// channel's (or the vault's) documents was published, for a calendar.
pub async fn list(app: &App, q: ListQuery) -> ApiResult<Value> {
    if let Some(ch) = &q.channel
        && !app.has_channel(ch)
    {
        return Err(ApiError::not_found("no such channel"));
    }
    let (from, to) = (bound(&q.from, "from")?, bound(&q.to, "to")?);
    let all_versions = match q.versions.as_deref() {
        None | Some("current") => false,
        Some("all") => true,
        Some(_) => return Err(ApiError::bad("versions is current or all")),
    };
    let limit = q.limit.unwrap_or(200).clamp(1, 1000);
    let author = q
        .author
        .as_deref()
        .map(|a| a.trim().trim_start_matches('@'));
    let tag = q.tag.as_deref().map(|t| t.trim().trim_start_matches('#'));
    let text = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty());

    // Documents of the channel, and when their versions were published.
    let (docs, activity) = {
        let idx = app.docs.read().unwrap();
        let mut docs: Vec<(Vec<String>, String)> = vec![];
        let mut activity: Vec<String> = vec![];
        for chain in idx.documents() {
            let Some(ch) = channel_of(app, &idx, &chain) else {
                continue;
            };
            if q.channel.as_deref().is_some_and(|c| c != ch) {
                continue;
            }
            let vs: Vec<&Version> = chain.iter().filter_map(|p| idx.version(p)).collect();
            activity.extend(vs.iter().map(|v| v.published.clone()));
            if author.is_some_and(|a| !vs.iter().any(|v| v.author == a))
                || tag.is_some_and(|t| {
                    !vs.iter()
                        .any(|v| v.tags.iter().any(|x| crate::names::same_tag(x, t)))
                })
            {
                continue;
            }
            if (from.is_some() || to.is_some())
                && !vs.iter().any(|v| {
                    time(&v.published)
                        .is_some_and(|t| from.is_none_or(|f| t >= f) && to.is_none_or(|e| t < e))
                })
            {
                continue;
            }
            docs.push((chain, ch));
        }
        (docs, activity)
    };

    // Text: ranked search over the candidates' Markdown, names for the rest.
    let mut matches: HashMap<usize, (f64, Value)> = HashMap::new();
    if let Some(text) = text {
        let mut owner: HashMap<String, usize> = HashMap::new();
        {
            let idx = app.docs.read().unwrap();
            for (i, (chain, _)) in docs.iter().enumerate() {
                let searched: Vec<&String> = if all_versions {
                    chain.iter().collect()
                } else {
                    chain.last().into_iter().collect()
                };
                for p in searched {
                    let present = idx.version(p).is_some_and(|v| v.present);
                    if present && file_kind(p) == "markdown" {
                        owner.insert(p.clone(), i);
                    }
                }
            }
        }
        if !owner.is_empty() {
            let mut paths: Vec<&String> = owner.keys().collect();
            paths.sort();
            let r = app
                .db
                .call(
                    "search",
                    json!({ "query": text, "where": "path IN (:paths)",
                            "params": { "paths": paths }, "limit": 1000 }),
                )
                .await
                .map_err(|e| match e.kind() {
                    "bad_request" => ApiError::bad(format!("q: {}", e)),
                    _ => e.into(),
                })?;
            if r["partial"].as_bool() != Some(true) {
                for h in r["hits"].as_array().cloned().unwrap_or_default() {
                    let Some(i) = h["path"].as_str().and_then(|p| owner.get(p)) else {
                        continue;
                    };
                    let score = h["score"].as_f64().unwrap_or(0.0);
                    if matches.get(i).is_none_or(|(s, _)| score > *s) {
                        matches.insert(
                            *i,
                            (
                                score,
                                json!({ "path": h["path"], "heading": h["heading"],
                                            "snippet": h["snippet"] }),
                            ),
                        );
                    }
                }
            }
        }
        let needle = text.to_lowercase();
        for (i, (chain, _)) in docs.iter().enumerate() {
            if matches.contains_key(&i) {
                continue;
            }
            if let Some(p) = chain
                .iter()
                .rev()
                .find(|p| name_of(p).to_lowercase().contains(&needle))
            {
                matches.insert(i, (0.0, json!({ "path": p, "heading": "", "snippet": "" })));
            }
        }
    }

    let idx = app.docs.read().unwrap();
    let mut out: Vec<(f64, String, Value)> = docs
        .iter()
        .enumerate()
        .filter(|(i, _)| text.is_none() || matches.contains_key(i))
        .map(|(i, (chain, ch))| {
            let mut j = doc_json(app, &idx, chain, ch, false);
            let mut score = 0.0;
            if let Some((s, m)) = matches.get(&i) {
                score = *s;
                let mut m = m.clone();
                if let Some(n) = m["path"]
                    .as_str()
                    .and_then(|p| chain.iter().position(|x| x == p))
                {
                    m["version"] = json!(n + 1);
                }
                j["match"] = m;
            }
            let updated = j["updated"].as_str().unwrap_or_default().to_string();
            (score, updated, j)
        })
        .collect();
    if text.is_some() {
        out.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
    } else {
        out.sort_by(|a, b| b.1.cmp(&a.1));
    }
    let total = out.len();
    let documents: Vec<Value> = out.into_iter().take(limit).map(|(_, _, j)| j).collect();
    Ok(json!({ "documents": documents, "total": total, "activity": activity }))
}

/// One document, with every version, from the path of any of its versions.
pub fn get(app: &App, path: &str) -> ApiResult<Value> {
    if !names::safe_vault_path(path) {
        return Err(ApiError::not_found("no such document"));
    }
    let idx = app.docs.read().unwrap();
    if !idx.knows(path) {
        return Err(ApiError::not_found("no such document"));
    }
    let chain = idx.chain(path);
    let ch =
        channel_of(app, &idx, &chain).ok_or_else(|| ApiError::not_found("no such document"))?;
    Ok(doc_json(app, &idx, &chain, &ch, true))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ulid_at(t: &str) -> String {
        ulid::Ulid::from_datetime(
            chrono::DateTime::parse_from_rfc3339(t)
                .unwrap()
                .with_timezone(&chrono::Utc)
                .into(),
        )
        .to_string()
    }

    fn att(id: &str, name: &str) -> String {
        format!("{}/{name}", crate::posts::attachments_dir(id))
    }

    #[test]
    fn chains_follow_replacements() {
        let (a, b, c) = (
            ulid_at("2026-12-01T10:00:00Z"),
            ulid_at("2026-12-02T10:00:00Z"),
            ulid_at("2026-12-03T10:00:00Z"),
        );
        let mut idx = Index::default();
        idx.set_post(
            &a,
            &json!({ "attachments": [format!("[[{}]]", att(&a, "PLAN.md")),
                                      format!("[[{}]]", att(&a, "pic.png"))],
                     "published": "2026-12-01T10:00:00Z", "author": "ana" }),
        );
        idx.set_post(
            &b,
            &json!({ "attachments": [format!("[[{}]]", att(&b, "PLAN.md"))],
                     "replaces": [{ "file": format!("[[{}]]", att(&b, "PLAN.md")),
                                    "previous": format!("[[{}]]", att(&a, "PLAN.md")) }],
                     "published": "2026-12-02T10:00:00Z", "author": "bot" }),
        );
        // Query results give lists as JSON text; a renamed new version.
        idx.set_post(
            &c,
            &json!({ "attachments": format!("[\"[[{}]]\"]", att(&c, "Plan v3.md")),
                     "replaces": format!("[{{\"file\":\"[[{}]]\",\"previous\":\"[[{}]]\"}}]",
                                         att(&c, "Plan v3.md"), att(&b, "PLAN.md")),
                     "published": "2026-12-03T10:00:00Z", "author": "ana" }),
        );
        let want = vec![
            att(&a, "PLAN.md"),
            att(&b, "PLAN.md"),
            att(&c, "Plan v3.md"),
        ];
        assert_eq!(idx.chain(&att(&b, "PLAN.md")), want);
        assert_eq!(idx.documents().len(), 2);

        // A deleted attachment stays in the chain, removed.
        idx.set_post(
            &b,
            &json!({ "replaces": [{ "file": format!("[[{}]]", att(&b, "PLAN.md")),
                                    "previous": format!("[[{}]]", att(&a, "PLAN.md")) }],
                     "published": "2026-12-02T10:00:00Z", "author": "bot" }),
        );
        assert_eq!(idx.chain(&att(&a, "PLAN.md")), want);
        assert!(!idx.version(&att(&b, "PLAN.md")).unwrap().present);

        // A post erased with its first version: the chain starts at a path known only as
        // `previous`.
        idx.remove_post(&a);
        assert_eq!(idx.chain(&att(&c, "Plan v3.md")), want);
        assert!(idx.knows(&att(&a, "PLAN.md")));
    }

    #[test]
    fn replacements_only_of_own_files() {
        let (a, b) = (
            ulid_at("2026-12-01T10:00:00Z"),
            ulid_at("2026-12-02T10:00:00Z"),
        );
        let p = json!({ "replaces": [
            { "file": format!("[[{}]]", att(&a, "x.md")), "previous": format!("[[{}]]", att(&b, "x.md")) },
            { "file": format!("[[{}]]", att(&b, "y.md")), "previous": format!("[[{}]]", att(&a, "y.md")) },
            { "file": "[[../z.md]]", "previous": format!("[[{}]]", att(&a, "y.md")) },
        ]});
        assert_eq!(
            replaces_of(&b, &p),
            vec![(att(&b, "y.md"), att(&a, "y.md"))]
        );
    }

    #[test]
    fn a_fork_keeps_the_latest_and_splits_the_other() {
        let (a, b, c) = (
            ulid_at("2026-12-01T10:00:00Z"),
            ulid_at("2026-12-02T10:00:00Z"),
            ulid_at("2026-12-03T10:00:00Z"),
        );
        let mut idx = Index::default();
        idx.set_post(
            &a,
            &json!({ "attachments": [format!("[[{}]]", att(&a, "d.md"))], "published": "1" }),
        );
        for (id, t) in [(&b, "2"), (&c, "3")] {
            idx.set_post(
                id,
                &json!({ "attachments": [format!("[[{}]]", att(id, "d.md"))],
                         "replaces": [{ "file": format!("[[{}]]", att(id, "d.md")),
                                        "previous": format!("[[{}]]", att(&a, "d.md")) }],
                         "published": t }),
            );
        }
        assert_eq!(
            idx.chain(&att(&a, "d.md")),
            vec![att(&a, "d.md"), att(&c, "d.md")]
        );
        assert_eq!(idx.chain(&att(&b, "d.md")), vec![att(&b, "d.md")]);
        assert_eq!(idx.documents().len(), 2);
    }
}

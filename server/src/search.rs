//! Searching the vault from one box: posts, scratchpad entries, channel descriptions and the
//! Markdown versions of documents (D22) by their text, and every document, Markdown or not, by
//! the names of its files.
//!
//! Text goes through one VaultDB ranked `search` (word forms, accents, phrases, `-excluded`)
//! over Sideband's folders, so all text matches share one ranking. Every hit is checked against
//! what Sideband knows (the sequence log, the channels, the document index): a stray file under
//! `Channels/`, a note left where a post was, or an earlier version of an edited post is never
//! shown. A document is listed once, with the version that matched best.

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App};
use crate::names::check_handle;
use crate::state::LogEntry;
use crate::{channels, documents, posts, scratchpad};

#[derive(Debug, Default, Deserialize)]
pub struct SearchQuery {
    pub q: Option<String>,
    /// Only this channel.
    pub channel: Option<String>,
    pub limit: Option<usize>,
}

/// What a hit is, from its path.
#[derive(Debug, PartialEq)]
enum Found {
    Channel(String),
    Scratchpad {
        channel: String,
        author: String,
    },
    /// A wiki page (D26); its title is its name, which participants chose.
    Wiki {
        channel: String,
        page: String,
    },
    /// A post, or a document's version: Sideband's state says which, if either.
    Other,
}

fn found(path: &str) -> Found {
    if let Some(ch) = channels::name_of(path) {
        return Found::Channel(ch.to_string());
    }
    if let Some((dir, file)) = path.rsplit_once('/')
        && let Some(ch) = dir
            .strip_prefix("Channels/")
            .and_then(|d| d.strip_suffix("/Scratchpad"))
        && scratchpad::folder(ch) == dir
        && let Some(author) = file.strip_suffix(".md").filter(|a| check_handle(a).is_ok())
    {
        return Found::Scratchpad {
            channel: ch.to_string(),
            author: author.to_string(),
        };
    }
    if let Some((ch, page)) = crate::wiki::page_of(path) {
        return Found::Wiki {
            channel: ch.to_string(),
            page: page.to_string(),
        };
    }
    Found::Other
}

/// Did VaultDB find it in what a participant wrote, not in Sideband's bookkeeping? `matched`
/// lists `text`, `title` (for posts and scratchpads, a file name Sideband made) or
/// `properties.<key>`; `keys` says which properties hold participants' words.
fn written(matched: &Value, keys: impl Fn(&str) -> bool) -> bool {
    matched.as_array().into_iter().flatten().any(|m| {
        let m = m.as_str().unwrap_or_default();
        m == "text" || m.strip_prefix("properties.").is_some_and(&keys)
    })
}

/// A channel's own frontmatter keys (D13), which hold no words of its participants.
const CHANNEL_BOOKKEEPING: &[&str] = &[
    "type",
    "name",
    "created",
    "created_by",
    "updated",
    "updated_by",
    "archived",
    "renamed_from",
    "renamed",
    "geo",
];

/// The words a file's name must contain: the query's, less operators and excluded words.
fn name_words(q: &str) -> Vec<String> {
    q.split_whitespace()
        .filter(|w| *w != "OR" && !w.starts_with('-'))
        .map(|w| {
            w.trim_matches(|c: char| c == '"' || c == '*')
                .to_lowercase()
        })
        .filter(|w| !w.is_empty())
        .collect()
}

/// Results, best first: text matches as VaultDB ranks them, then documents found only by a
/// file's name, newest first. When no file has every word, `suggestions` are spellings that
/// would match.
pub async fn search(app: &App, q: SearchQuery) -> ApiResult<Value> {
    let text = q.q.as_deref().map(str::trim).unwrap_or_default();
    if text.is_empty() {
        return Ok(json!({ "results": [], "total": 0, "suggestions": [] }));
    }
    let channel = q.channel.as_deref();
    if let Some(ch) = channel
        && !app.has_channel(ch)
    {
        return Err(ApiError::not_found("no such channel"));
    }
    let limit = q.limit.unwrap_or(100).clamp(1, 500);

    // A channel's files are in its folder, its documents' versions under `Attachments/`.
    let (cond, params) = match channel {
        None => (
            "(path LIKE 'Channels/%' OR path LIKE 'Attachments/%')",
            json!({}),
        ),
        Some(ch) => (
            "(path LIKE :prefix OR path IN (:docs))",
            json!({ "prefix": format!("{}/%", posts::channel_dir(ch)),
                    "docs": documents::markdown_in(app, ch) }),
        ),
    };
    let r = app
        .db
        .call(
            "search",
            json!({ "query": text, "where": cond, "params": params,
                    "limit": (limit * 2).min(1000) }),
        )
        .await
        .map_err(|e| match e.kind() {
            "bad_request" => ApiError::bad(format!("q: {e}")),
            _ => e.into(),
        })?;

    let mut suggestions: Vec<Value> = vec![];
    let mut hits: Vec<Value> = vec![];
    if r["partial"].as_bool() == Some(true) {
        for g in r["groups"].as_array().into_iter().flatten() {
            for s in g["suggestions"].as_array().into_iter().flatten() {
                if !suggestions.contains(&s["text"]) {
                    suggestions.push(s["text"].clone());
                }
            }
        }
    } else {
        hits = r["hits"].as_array().cloned().unwrap_or_default();
    }

    // In VaultDB's order; posts are loaded together, then put in their places.
    enum Slot {
        Ready(Value),
        Post(usize, Value),
    }
    let mut slots: Vec<Slot> = vec![];
    let mut entries: Vec<LogEntry> = vec![];
    let mut docs_seen: HashSet<String> = HashSet::new();
    for h in &hits {
        let Some(path) = h["path"].as_str() else {
            continue;
        };
        let m = json!({ "heading": h["heading"], "snippet": h["snippet"] });
        match found(path) {
            Found::Channel(ch) => {
                // Its description, topic and properties; its title is `_channel`.
                if app.has_channel(&ch)
                    && written(&h["matched"], |k| !CHANNEL_BOOKKEEPING.contains(&k))
                {
                    slots.push(Slot::Ready(
                        json!({ "kind": "channel", "channel": ch, "match": m }),
                    ));
                }
            }
            Found::Scratchpad { channel, author } => {
                if app.has_channel(&channel) && written(&h["matched"], |_| false) {
                    slots.push(Slot::Ready(
                        json!({ "kind": "scratchpad", "channel": channel,
                                                   "author": author, "match": m }),
                    ));
                }
            }
            Found::Wiki { channel: ch, page } => {
                if app.has_channel(&ch) && channel.is_none_or(|c| c == ch) {
                    slots.push(Slot::Ready(
                        json!({ "kind": "wiki", "channel": ch, "page": page, "match": m }),
                    ));
                }
            }
            Found::Other => {
                if let Some((id, mut d)) = documents::of_version(app, path, channel) {
                    if docs_seen.insert(id) {
                        d["match"]["heading"] = h["heading"].clone();
                        d["match"]["snippet"] = h["snippet"].clone();
                        slots.push(Slot::Ready(json!({ "kind": "document", "document": d })));
                    }
                } else if written(&h["matched"], |k| {
                    ["summary", "rationale", "tags"].contains(&k)
                }) && let Some(e) = app.st.post_by_path(path)?
                    && channel.is_none_or(|c| c == e.channel)
                {
                    entries.push(e);
                    slots.push(Slot::Post(entries.len() - 1, m));
                }
            }
        }
    }
    // As clients list them (no body); not notes left where a post was moved or deleted.
    let loaded = posts::load(app, &entries, false).await?;
    let mut results: Vec<Value> = slots
        .into_iter()
        .filter_map(|s| match s {
            Slot::Ready(v) => Some(v),
            Slot::Post(i, m) => {
                let p = &loaded[i];
                (p.get("missing").is_none() && p["moved"].is_null() && p["deleted"].is_null())
                    .then(|| json!({ "kind": "post", "post": p, "match": m }))
            }
        })
        .collect();

    // Every attachment, by its name: after the text matches.
    let words = name_words(text);
    if !words.is_empty() {
        for (id, d) in documents::by_name(app, &words, channel) {
            if docs_seen.insert(id) {
                results.push(json!({ "kind": "document", "document": d }));
            }
        }
    }
    let total = results.len();
    results.truncate(limit);
    Ok(json!({ "results": results, "total": total, "suggestions": suggestions }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hits_are_told_apart_by_path() {
        assert_eq!(
            found("Channels/plaza/_channel.md"),
            Found::Channel("plaza".into())
        );
        assert_eq!(
            found("Channels/plaza/Scratchpad/arturo.md"),
            Found::Scratchpad {
                channel: "plaza".into(),
                author: "arturo".into()
            }
        );
        for other in [
            "Channels/plaza/Scratchpad/Removed/arturo/01ABC.md",
            "Channels/plaza/Posts/2026-12/x.md",
            "Channels/Bad Name/_channel.md",
            "Attachments/2026-12/01ABC/PLAN.md",
        ] {
            assert_eq!(found(other), Found::Other, "{other}");
        }
    }

    #[test]
    fn only_words_participants_wrote_count() {
        let summary = |k: &str| k == "summary";
        assert!(written(&json!(["text"]), summary));
        assert!(written(&json!(["title", "properties.summary"]), summary));
        assert!(!written(
            &json!(["title", "properties.attachments"]),
            summary
        ));
        assert!(!written(&json!(["title"]), |_| true));
    }

    #[test]
    fn names_take_the_words_not_the_operators() {
        assert_eq!(
            name_words(r#"quokka "Map" OR plan* -draft"#),
            ["quokka", "map", "plan"]
        );
        assert!(name_words("-x OR").is_empty());
    }
}

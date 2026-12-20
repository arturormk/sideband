//! Flags (D32): a participant dog-ears a post for themselves, "this needs my attention",
//! and takes the flag away when it no longer does. Kept in their profile as one property,
//! a list of post ids, the newest flag last:
//!
//! ```yaml
//! flags: [01JF…, 01JG…]
//! ```
//!
//! A flag is set and cleared by its participant only, on themselves: nobody flags a post for
//! someone else, and clearing one records nothing (no "done"). Sideband judges nothing and
//! notifies nobody (C5, C15, C24). Like the channel layout (D24) it is readable by anyone who
//! reads the vault (D2), and clients show who flagged a post. Ids, never paths: a post keeps its
//! id when it moves (D14) or its channel is renamed (D16).

use std::collections::HashSet;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Event};
use crate::names;
use crate::participants::Member;

/// The profile property that holds them.
pub const PROPERTY: &str = "flags";
/// The most flags one participant keeps.
pub const MAX_FLAGS: usize = 1000;

/// Read flags as written (by Sideband, or in the vault by hand): the post ids, in order, each
/// once, and what was left out and why.
pub fn parse(v: &Value) -> (Vec<String>, Vec<String>) {
    let mut problems = vec![];
    let mut seen = HashSet::new();
    let mut ids = vec![];
    let list = match v {
        Value::Null => return (ids, problems),
        Value::Array(a) => a,
        _ => {
            problems.push("flags is a list of post ids".into());
            return (ids, problems);
        }
    };
    for x in list {
        match x.as_str().map(str::trim) {
            Some(id) if names::is_ulid(id) => {
                if seen.insert(id.to_string()) {
                    ids.push(id.to_string());
                }
            }
            _ => problems.push(format!("{x} is not a post id")),
        }
    }
    if ids.len() > MAX_FLAGS {
        problems.push(format!(
            "more than {MAX_FLAGS} flags: the oldest are left out"
        ));
        ids.drain(..ids.len() - MAX_FLAGS);
    }
    (ids, problems)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FlagInput {
    /// The post's id.
    pub post: String,
    /// true: flag it; false: take your flag away.
    pub flagged: bool,
}

/// Flag a post for yourself, or take your flag away. Returns your flags, newest last.
pub async fn set(app: &App, m: &Member, i: FlagInput) -> ApiResult<Value> {
    let id = i.post.trim().to_string();
    if !names::is_ulid(&id) {
        return Err(ApiError::bad("post: not a post id"));
    }
    // A flag goes on a post that exists; one on a post gone from the vault can still go.
    if i.flagged && app.st.post_by_id(&id)?.is_none() {
        return Err(ApiError::not_found("no such post"));
    }
    app.allow(&m.handle, "flags", 120)?;
    let path = app
        .people
        .read()
        .unwrap()
        .by_handle(&m.handle)
        .map(|p| p.path.clone())
        .ok_or_else(|| ApiError::new(403, "no_handle", "choose a handle first"))?;
    let mut flags = vec![];
    let mut done = false;
    for _ in 0..3 {
        let n = app
            .db
            .read_note(&path)
            .await?
            .ok_or_else(|| ApiError::not_found("your profile isn't in the vault"))?;
        // Flags added elsewhere meanwhile (another tab, Obsidian) stay: only this one changes.
        let (current, _) = parse(&n["properties"][PROPERTY]);
        flags = current.clone();
        flags.retain(|f| *f != id);
        if i.flagged {
            if flags.len() >= MAX_FLAGS {
                return Err(ApiError::new(
                    409,
                    "too_many_flags",
                    format!("you have {MAX_FLAGS} flags: take some away first"),
                ));
            }
            flags.push(id.clone());
        }
        // Already as asked: nothing to write.
        if current.contains(&id) == i.flagged {
            flags = current;
            done = true;
            break;
        }
        let mut args = json!({ "path": path, "expected_revision": n["revision"] });
        if flags.is_empty() {
            args["remove"] = json!([PROPERTY]);
        } else {
            args["set"] = json!({ PROPERTY: flags });
        }
        if crate::scratchpad::write(app, &path, "update_properties", args)
            .await?
            .is_some()
        {
            done = true;
            break;
        }
    }
    if !done {
        return Err(ApiError::new(
            409,
            "changed",
            "your profile keeps changing elsewhere; try again",
        ));
    }
    {
        let mut dir = app.people.write().unwrap();
        if let Some(mut p) = dir.by_handle(&m.handle).cloned() {
            p.flags = flags.clone();
            dir.add(p);
        }
    }
    app.emit(Event::Flags {
        handle: m.handle.clone(),
    });
    Ok(json!({ "flags": flags }))
}

#[derive(Debug, Deserialize)]
pub struct ListQuery {
    /// Only this participant's flags.
    pub handle: Option<String>,
    /// `summary` (no body, the default) or `full` (body and HTML).
    pub detail: Option<String>,
}

/// Every participant's flagged posts (or one participant's), newest flag first, as post
/// summaries; a post no longer in the vault is listed by id with `missing`.
pub async fn list(app: &App, q: ListQuery) -> ApiResult<Value> {
    let full = match q.detail.as_deref() {
        None | Some("summary") => false,
        Some("full") => true,
        Some(_) => return Err(ApiError::bad("detail is summary or full")),
    };
    let people = {
        let dir = app.people.read().unwrap();
        match &q.handle {
            Some(h) => vec![
                dir.by_handle(h)
                    .cloned()
                    .ok_or_else(|| ApiError::not_found("no such participant"))?,
            ],
            None => dir.all(),
        }
    };
    let mut out = vec![];
    for p in people {
        if p.flags.is_empty() && q.handle.is_none() {
            continue;
        }
        let mut entries = vec![];
        let mut order = vec![];
        for id in p.flags.iter().rev() {
            match app.st.post_by_id(id)? {
                Some(e) => {
                    order.push(Some(entries.len()));
                    entries.push(e);
                }
                None => order.push(None),
            }
        }
        let mut loaded = crate::posts::load(app, &entries, full).await?;
        let posts: Vec<Value> = order
            .iter()
            .zip(p.flags.iter().rev())
            .map(|(i, id)| match i {
                Some(i) => std::mem::take(&mut loaded[*i]),
                None => json!({ "id": id, "missing": true }),
            })
            .collect();
        out.push(json!({ "handle": p.handle, "kind": p.kind, "posts": posts }));
    }
    Ok(json!({ "participants": out }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_keeps_ids_once_in_order() {
        let a = "01JF0000000000000000000000";
        let b = "01JG0000000000000000000000";
        let (ids, problems) = parse(&json!([a, "nope", b, a, 3]));
        assert_eq!(ids, vec![a, b]);
        assert_eq!(problems.len(), 2);
        assert_eq!(parse(&Value::Null), (vec![], vec![]));
        assert_eq!(parse(&json!("x")).1.len(), 1);
    }
}

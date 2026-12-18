//! Each participant's own channel layout (D24): folders, and a name shown for a channel, seen by
//! that participant only. Kept in their profile as one property, `channel_layout`:
//!
//! ```yaml
//! channel_layout:
//!   folders: [Retail, Retail/Mexico, Kanban]
//!   channels:
//!     ccportalmarina: {name: "(2024) ccportalmarina", folder: Retail/Mexico}
//! ```
//!
//! Sideband gives it no meaning: channels, posts and the API keep the channel's real name, and
//! nobody else's view changes (C5, C37). It is readable in the vault, as theme and language
//! (D15). A channel without an entry is in the root under its own name.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::names::check_channel;

/// The profile property that holds it.
pub const PROPERTY: &str = "channel_layout";
/// Folders nest at most this deep.
pub const MAX_DEPTH: usize = 3;
/// Characters in one level of a folder's path.
pub const MAX_SEGMENT: usize = 64;
/// Characters in a channel's shown name.
pub const MAX_NAME: usize = 100;
pub const MAX_FOLDERS: usize = 300;
pub const MAX_CHANNELS: usize = 2000;

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// None: the root.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub folder: Option<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Layout {
    /// Every folder, parents included, sorted; empty ones too.
    pub folders: Vec<String>,
    pub channels: BTreeMap<String, Entry>,
}

impl Layout {
    pub fn is_empty(&self) -> bool {
        self.folders.is_empty() && self.channels.is_empty()
    }

    pub fn to_value(&self) -> Value {
        json!({ "folders": self.folders, "channels": self.channels })
    }

    /// The same layout with channel `old` called `new` (D16): its entry keeps its place.
    /// None when it has no entry for `old`.
    pub fn renamed(&self, old: &str, new: &str) -> Option<Layout> {
        let e = self.channels.get(old)?.clone();
        let mut l = self.clone();
        l.channels.remove(old);
        // An entry already made for the new name wins.
        l.channels.entry(new.to_string()).or_insert(e);
        Some(l)
    }
}

fn clean_text(s: &str) -> Option<&str> {
    let s = s.trim();
    (!s.is_empty() && !s.chars().any(char::is_control)).then_some(s)
}

/// A folder's path, normalised (each level trimmed), or why it isn't one.
pub fn check_folder(path: &str) -> Result<String, String> {
    let mut levels = vec![];
    for seg in path.split('/') {
        let s = clean_text(seg).ok_or_else(|| {
            format!("folder {path:?}: each level is some text, without control characters")
        })?;
        if s.chars().count() > MAX_SEGMENT {
            return Err(format!(
                "folder {path:?}: a level is at most {MAX_SEGMENT} characters"
            ));
        }
        levels.push(s);
    }
    if levels.len() > MAX_DEPTH {
        return Err(format!(
            "folder {path:?}: folders nest at most {MAX_DEPTH} deep"
        ));
    }
    Ok(levels.join("/"))
}

/// Read a layout as written (by a client, or in the vault by hand): what is valid, and what
/// was left out and why. Missing parent folders are added; entries that change nothing go.
pub fn parse(v: &Value) -> (Layout, Vec<String>) {
    let mut problems = vec![];
    let mut folders = BTreeSet::new();
    let mut channels = BTreeMap::new();
    let obj = match v {
        Value::Null => return (Layout::default(), problems),
        Value::Object(o) => o,
        _ => {
            problems.push("the layout is a map with folders and channels".into());
            return (Layout::default(), problems);
        }
    };
    for k in obj.keys() {
        if k != "folders" && k != "channels" {
            problems.push(format!("unknown key {k:?} (folders, channels)"));
        }
    }
    let add_folder = |f: &str, folders: &mut BTreeSet<String>| -> Result<String, String> {
        let f = check_folder(f)?;
        let mut at = String::new();
        for seg in f.split('/') {
            if !at.is_empty() {
                at.push('/');
            }
            at.push_str(seg);
            folders.insert(at.clone());
        }
        Ok(f)
    };
    match &obj.get("folders") {
        None | Some(Value::Null) => {}
        Some(Value::Array(a)) => {
            for f in a {
                match f.as_str() {
                    Some(s) => {
                        if let Err(e) = add_folder(s, &mut folders) {
                            problems.push(e);
                        }
                    }
                    None => problems.push(format!("folder {f}: a folder is text")),
                }
            }
        }
        Some(x) => problems.push(format!("folders is a list, not {x}")),
    }
    match &obj.get("channels") {
        None | Some(Value::Null) => {}
        Some(Value::Object(m)) => {
            for (ch, e) in m {
                if let Err(err) = check_channel(ch) {
                    problems.push(format!("channel {ch:?}: {err}"));
                    continue;
                }
                let Some(e) = e.as_object() else {
                    problems.push(format!("channel {ch}: a map with name and folder"));
                    continue;
                };
                let mut entry = Entry::default();
                for (k, v) in e {
                    match (k.as_str(), v) {
                        (_, Value::Null) => {}
                        ("name", Value::String(s)) => match clean_text(s) {
                            Some(n) if n.chars().count() > MAX_NAME => problems.push(format!(
                                "channel {ch}: a name is at most {MAX_NAME} characters"
                            )),
                            Some(n) if n != ch => entry.name = Some(n.to_string()),
                            Some(_) => {}
                            None if s.trim().is_empty() => {}
                            None => problems
                                .push(format!("channel {ch}: no control characters in a name")),
                        },
                        ("folder", Value::String(s)) if s.trim().is_empty() => {}
                        ("folder", Value::String(s)) => match add_folder(s, &mut folders) {
                            Ok(f) => entry.folder = Some(f),
                            Err(e) => problems.push(format!("channel {ch}: {e}")),
                        },
                        ("name" | "folder", x) => {
                            problems.push(format!("channel {ch}: {k} is text, not {x}"))
                        }
                        _ => problems.push(format!("channel {ch}: unknown key {k:?}")),
                    }
                }
                if entry != Entry::default() {
                    channels.insert(ch.clone(), entry);
                }
            }
        }
        Some(x) => problems.push(format!("channels is a map, not {x}")),
    }
    if folders.len() > MAX_FOLDERS {
        problems.push(format!("at most {MAX_FOLDERS} folders"));
    }
    if channels.len() > MAX_CHANNELS {
        problems.push(format!("at most {MAX_CHANNELS} channels"));
    }
    (
        Layout {
            folders: folders.into_iter().collect(),
            channels,
        },
        problems,
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folders_are_checked_and_completed() {
        let (l, p) = parse(&json!({
            "folders": ["Kanban", " Retail / Mexico ", "Retail/Mexico"],
            "channels": {
                "plaza": { "name": " (2024) Plaza ", "folder": "Kanban/Doing" },
                "general": { "name": "general" },
                "lab": {},
            }
        }));
        assert!(p.is_empty(), "{p:?}");
        assert_eq!(
            l.folders,
            ["Kanban", "Kanban/Doing", "Retail", "Retail/Mexico"]
        );
        assert_eq!(
            l.channels.keys().collect::<Vec<_>>(),
            ["plaza"],
            "entries that change nothing go"
        );
        assert_eq!(l.channels["plaza"].name.as_deref(), Some("(2024) Plaza"));
        assert_eq!(l.channels["plaza"].folder.as_deref(), Some("Kanban/Doing"));
    }

    #[test]
    fn problems_are_reported_and_left_out() {
        let long = "x".repeat(MAX_SEGMENT + 1);
        for bad in [
            json!({ "folders": ["a/b/c/d"] }),
            json!({ "folders": ["a//b"] }),
            json!({ "folders": [long] }),
            json!({ "folders": ["a\tb"] }),
            json!({ "folders": [3] }),
            json!({ "folders": "a" }),
            json!({ "channels": { "Bad Name": { "name": "x" } } }),
            json!({ "channels": { "ok": { "name": "x".repeat(MAX_NAME + 1) } } }),
            json!({ "channels": { "ok": { "colour": "red" } } }),
            json!({ "channels": { "ok": { "folder": 7 } } }),
            json!({ "other": 1 }),
            json!([1]),
        ] {
            let (_, p) = parse(&bad);
            assert!(!p.is_empty(), "{bad}");
        }
        let (l, p) = parse(&json!({ "folders": ["a/b/c/d", "ok"] }));
        assert_eq!((l.folders, p.len()), (vec!["ok".to_string()], 1));
        assert_eq!(parse(&Value::Null), (Layout::default(), vec![]));
    }

    #[test]
    fn a_rename_keeps_the_entry() {
        let (l, _) = parse(&json!({ "channels": { "old": { "name": "Mine" } } }));
        let r = l.renamed("old", "new").unwrap();
        assert_eq!(r.channels["new"].name.as_deref(), Some("Mine"));
        assert!(!r.channels.contains_key("old"));
        assert!(r.renamed("old", "x").is_none());
    }
}

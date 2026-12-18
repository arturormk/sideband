//! Channels (§8, D13). A channel is a folder `Channels/<name>/`, described by
//! `Channels/<name>/_channel.md`: its frontmatter holds the topic, whether it is archived and
//! who created and last changed it; its body is the description. The vault is authoritative:
//! the list is loaded from it at startup and kept current from `changes`, so a channel made or
//! edited in Obsidian is as good as one made here. The configured channels are created at
//! startup when missing.
//!
//! Any participant may create a channel, change its topic and description, and archive it or
//! bring it back (D2: no permissions finer than the vault). An archived channel stays readable
//! but takes no new posts or scratchpad edits. Nothing is deleted, and participants never
//! change a name: it is the folder every post of the channel lives in. An administrator can,
//! with the server stopped (`sideband rename-channel`, D16, `rename`).

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Event, now};
use crate::names::check_channel;
use crate::participants::Member;
use crate::posts::channel_dir;

pub const TYPE: &str = "sideband-channel";
/// A topic is one line of at most this many characters.
const TOPIC_MAX: usize = 200;
/// A description is at most this many bytes of Markdown.
const DESCRIPTION_MAX: usize = 16 * 1024;

#[derive(Debug, Clone)]
pub struct Channel {
    pub name: String,
    pub topic: String,
    pub description: String,
    pub archived: bool,
    pub created: Option<String>,
    pub created_by: Option<String>,
    pub updated: Option<String>,
    pub updated_by: Option<String>,
    pub revision: String,
}

/// The channels described in the vault, by name.
#[derive(Default)]
pub struct Registry {
    map: BTreeMap<String, Channel>,
}

impl Registry {
    pub fn get(&self, name: &str) -> Option<&Channel> {
        self.map.get(name)
    }
    pub fn insert(&mut self, c: Channel) {
        self.map.insert(c.name.clone(), c);
    }
    pub fn remove(&mut self, name: &str) -> Option<Channel> {
        self.map.remove(name)
    }
    pub fn names(&self) -> Vec<String> {
        self.map.keys().cloned().collect()
    }
    pub fn all(&self) -> Vec<Channel> {
        self.map.values().cloned().collect()
    }
}

pub fn path_of(channel: &str) -> String {
    format!("{}/_channel.md", channel_dir(channel))
}

/// The channel a path describes, if it is `Channels/<name>/_channel.md` with a valid name.
pub fn name_of(path: &str) -> Option<&str> {
    let name = path
        .strip_prefix("Channels/")?
        .strip_suffix("/_channel.md")?;
    check_channel(name).is_ok().then_some(name)
}

/// A channel from a note as VaultDB returns it (`read_notes` with `part: "body"`), checked.
fn from_note(n: &Value) -> Option<Channel> {
    let path = n["path"].as_str()?;
    let name = name_of(path)?;
    let p = &n["properties"];
    if p["type"].as_str() != Some(TYPE) {
        return None;
    }
    if let Some(other) = p["name"].as_str()
        && other != name
    {
        tracing::warn!("{path}: name {other:?} differs from its folder; the folder's name counts");
    }
    let s = |k: &str| p[k].as_str().map(str::to_string).filter(|v| !v.is_empty());
    // Properties come back as text as written: `archived: true` is "true".
    let archived = match &p["archived"] {
        Value::Bool(b) => *b,
        Value::String(v) => v.eq_ignore_ascii_case("true"),
        _ => false,
    };
    Some(Channel {
        name: name.to_string(),
        topic: s("topic").unwrap_or_default(),
        description: n["body"].as_str().unwrap_or("").trim().to_string(),
        archived,
        created: s("created"),
        created_by: s("created_by"),
        updated: s("updated"),
        updated_by: s("updated_by"),
        revision: n["revision"].as_str().unwrap_or_default().to_string(),
    })
}

/// Create the description of each configured channel that has none.
pub async fn ensure(app: &App) -> anyhow::Result<()> {
    for c in &app.cfg.server.channels {
        let path = path_of(c);
        if app.db.read_note(&path).await?.is_some() {
            continue;
        }
        let props = json!({ "type": TYPE, "name": c, "topic": "", "created": now() });
        let args = json!({ "path": path, "properties": props, "body": "" });
        if crate::scratchpad::write(app, &path, "create_note", args)
            .await
            .map_err(|e| anyhow::anyhow!("creating {path}: {}", e.message))?
            .is_some()
        {
            tracing::info!("created channel {c}");
        }
    }
    Ok(())
}

/// Load every channel described in the vault.
pub async fn load(app: &App) -> anyhow::Result<usize> {
    let rows = app
        .db
        .query_all(
            "SELECT path FROM documents WHERE type = :type AND path > :after ORDER BY path",
            json!({ "type": TYPE }),
        )
        .await?;
    let paths: Vec<String> = rows
        .iter()
        .filter_map(|r| r[0].as_str())
        .filter(|p| name_of(p).is_some())
        .map(str::to_string)
        .collect();
    let mut reg = Registry::default();
    for n in app.db.read_many(&paths).await? {
        if let Some(c) = from_note(&n) {
            reg.insert(c);
        }
    }
    let count = reg.map.len();
    *app.channels.write().unwrap() = reg;
    Ok(count)
}

/// Read one channel's description again (it changed), updating the list; None when it is gone.
pub async fn reload(app: &App, name: &str) -> anyhow::Result<Option<Channel>> {
    let n = app.db.read_many(&[path_of(name)]).await?.into_iter().next();
    let c = n.as_ref().and_then(from_note);
    let mut reg = app.channels.write().unwrap();
    match &c {
        Some(c) => reg.insert(c.clone()),
        None => {
            reg.remove(name);
        }
    }
    Ok(c)
}

fn to_json(app: &App, c: &Channel) -> ApiResult<Value> {
    Ok(json!({
        "name": c.name,
        "topic": c.topic,
        "description": c.description,
        "description_html": app.render(&c.description, &channel_dir(&c.name)),
        "archived": c.archived,
        "created": c.created,
        "created_by": c.created_by,
        "updated": c.updated,
        "updated_by": c.updated_by,
        "revision": c.revision,
        "last_seq": app.st.last_seq(&c.name)?,
        "posts": app.st.post_count(&c.name)?,
    }))
}

/// Every channel, archived ones too: the configured ones in their order, then the rest by name.
pub fn list(app: &App) -> ApiResult<Value> {
    let mut all = app.channels.read().unwrap().all();
    let rank = |c: &Channel| {
        app.cfg
            .server
            .channels
            .iter()
            .position(|n| *n == c.name)
            .unwrap_or(usize::MAX)
    };
    all.sort_by(|a, b| rank(a).cmp(&rank(b)).then_with(|| a.name.cmp(&b.name)));
    let out: Vec<Value> = all
        .iter()
        .map(|c| to_json(app, c))
        .collect::<ApiResult<_>>()?;
    Ok(json!({ "channels": out }))
}

pub fn get(app: &App, name: &str) -> ApiResult<Value> {
    let c = app
        .channels
        .read()
        .unwrap()
        .get(name)
        .cloned()
        .ok_or_else(|| ApiError::not_found("no such channel"))?;
    to_json(app, &c)
}

fn check_topic(t: &str) -> ApiResult<()> {
    if t.contains(['\n', '\r']) || t.chars().count() > TOPIC_MAX {
        return Err(ApiError::bad(format!(
            "a topic is one line of at most {TOPIC_MAX} characters"
        )));
    }
    Ok(())
}

fn check_description(d: &str) -> ApiResult<()> {
    if d.len() > DESCRIPTION_MAX {
        return Err(ApiError::new(
            413,
            "too_large",
            format!("a description is at most {} KiB", DESCRIPTION_MAX / 1024),
        ));
    }
    Ok(())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewChannel {
    pub name: String,
    #[serde(default)]
    pub topic: String,
    #[serde(default)]
    pub description: String,
}

/// Create a channel. Its name is final here (an administrator may rename it offline, D16).
pub async fn create(app: &App, m: &Member, i: NewChannel) -> ApiResult<Value> {
    let name = i.name.trim();
    check_channel(name).map_err(|_| {
        ApiError::bad(
            "a channel name is 1 to 64 lowercase letters, digits, '-' or '_', starting with a letter or digit",
        )
    })?;
    let topic = i.topic.trim();
    let description = i.description.trim();
    check_topic(topic)?;
    check_description(description)?;
    app.allow(
        &m.handle,
        "channel",
        app.cfg.limits.channel_changes_per_minute,
    )?;
    let taken = || {
        ApiError::new(
            409,
            "channel_exists",
            format!("there is already a channel {name} (it may be archived)"),
        )
    };
    if app.has_channel(name) {
        return Err(taken());
    }
    let path = path_of(name);
    let created = now();
    let props = json!({ "type": TYPE, "name": name, "topic": topic,
                        "created": created, "created_by": m.handle });
    let body = if description.is_empty() {
        String::new()
    } else {
        format!("{description}\n")
    };
    let args = json!({ "path": path, "properties": props, "body": body });
    let Some(r) = crate::scratchpad::write(app, &path, "create_note", args).await? else {
        return Err(taken());
    };
    let c = Channel {
        name: name.to_string(),
        topic: topic.to_string(),
        description: description.to_string(),
        archived: false,
        created: Some(created),
        created_by: Some(m.handle.clone()),
        updated: None,
        updated_by: None,
        revision: r["revision"].as_str().unwrap_or_default().to_string(),
    };
    app.channels.write().unwrap().insert(c.clone());
    tracing::info!("{} created channel {name}", m.handle);
    app.emit(Event::Channel { name: name.into() });
    to_json(app, &c)
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ChannelChange {
    /// The channel's revision as last seen (from the list): a change made since is reported
    /// (409 `channel_changed`, with the channel as it is now), never overwritten.
    pub revision: String,
    pub topic: Option<String>,
    pub description: Option<String>,
    pub archived: Option<bool>,
}

/// Change a channel's topic or description, or archive it or bring it back.
pub async fn change(app: &App, m: &Member, name: &str, i: ChannelChange) -> ApiResult<Value> {
    if !app.has_channel(name) {
        return Err(ApiError::not_found("no such channel"));
    }
    let topic = i.topic.as_deref().map(str::trim);
    let description = i.description.as_deref().map(str::trim);
    if let Some(t) = topic {
        check_topic(t)?;
    }
    if let Some(d) = description {
        check_description(d)?;
    }
    app.allow(
        &m.handle,
        "channel",
        app.cfg.limits.channel_changes_per_minute,
    )?;
    let path = path_of(name);
    let changed = |c: Option<Channel>| -> ApiResult<ApiError> {
        let current = match c {
            Some(c) => to_json(app, &c)?,
            None => Value::Null,
        };
        Ok(ApiError::new(
            409,
            "channel_changed",
            "the channel was changed meanwhile; look at it again",
        )
        .with(json!({ "current": current })))
    };

    let now_ = reload(app, name)
        .await?
        .ok_or_else(|| ApiError::not_found("no such channel"))?;
    if now_.revision != i.revision {
        return Err(changed(Some(now_))?);
    }
    let mut set = serde_json::Map::new();
    if let Some(t) = topic
        && t != now_.topic
    {
        set.insert("topic".into(), json!(t));
    }
    if let Some(a) = i.archived
        && a != now_.archived
    {
        set.insert("archived".into(), json!(a));
    }
    let new_description = description.filter(|d| *d != now_.description);
    if set.is_empty() && new_description.is_none() {
        let mut v = to_json(app, &now_)?;
        v["changed"] = json!(false);
        return Ok(v);
    }
    set.insert("updated".into(), json!(now()));
    set.insert("updated_by".into(), json!(m.handle));

    // The properties first: the rest of the frontmatter stays byte for byte.
    let args = json!({ "path": path, "expected_revision": now_.revision, "set": set });
    let Some(r) = crate::scratchpad::write(app, &path, "update_properties", args).await? else {
        return Err(changed(reload(app, name).await?)?);
    };
    // Then the description, the body, after the frontmatter as it is on disk.
    if let Some(d) = new_description {
        let rev = r["revision"].as_str().unwrap_or_default();
        let n = app
            .db
            .call("read_note", json!({ "path": path, "part": "all" }))
            .await?;
        if n["revision"].as_str() != Some(rev) {
            return Err(changed(reload(app, name).await?)?);
        }
        let content = n["content"].as_str().unwrap_or("");
        let body_line = n["body_line"].as_u64().unwrap_or(1).max(1) as usize;
        let mut new: String = content.split_inclusive('\n').take(body_line - 1).collect();
        if !new.is_empty() && !new.ends_with('\n') {
            new.push('\n');
        }
        if !d.is_empty() {
            new.push_str(d);
            new.push('\n');
        }
        let args = json!({ "path": path, "expected_revision": rev, "content": new });
        if crate::scratchpad::write(app, &path, "replace_note", args)
            .await?
            .is_none()
        {
            return Err(changed(reload(app, name).await?)?);
        }
    }
    let c = reload(app, name)
        .await?
        .ok_or_else(|| ApiError::not_found("no such channel"))?;
    let what: Vec<&str> = [
        topic.filter(|_| set.contains_key("topic")).map(|_| "topic"),
        new_description.map(|_| "description"),
        i.archived
            .filter(|_| set.contains_key("archived"))
            .map(|a| if a { "archived" } else { "unarchived" }),
    ]
    .into_iter()
    .flatten()
    .collect();
    tracing::info!("{} changed channel {name}: {}", m.handle, what.join(", "));
    app.emit(Event::Channel { name: name.into() });
    let mut v = to_json(app, &c)?;
    v["changed"] = json!(true);
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_from_paths() {
        assert_eq!(name_of("Channels/general/_channel.md"), Some("general"));
        assert_eq!(name_of("Channels/a/b/_channel.md"), None);
        assert_eq!(name_of("Channels/General/_channel.md"), None);
        assert_eq!(name_of("Channels/general/Posts/x.md"), None);
        assert_eq!(name_of("Other/general/_channel.md"), None);
    }

    #[test]
    fn channels_from_notes() {
        let n = json!({
            "path": "Channels/ideas/_channel.md", "revision": "blake3:1",
            "properties": { "type": "sideband-channel", "name": "ideas", "topic": "Ideas",
                            "archived": "true", "created_by": "arturo" },
            "body": "\nWhat could be.\n"
        });
        let c = from_note(&n).unwrap();
        assert_eq!(c.name, "ideas");
        assert_eq!(c.topic, "Ideas");
        assert!(c.archived);
        assert_eq!(c.description, "What could be.");
        assert_eq!(c.created_by.as_deref(), Some("arturo"));
        assert_eq!(c.updated, None);

        let mut other = n.clone();
        other["properties"]["type"] = json!("note");
        assert!(from_note(&other).is_none());
        let mut open = n.clone();
        open["properties"]["archived"] = json!("false");
        assert!(!from_note(&open).unwrap().archived);
    }
}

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
//!
//! Its other frontmatter properties are the channel's own (D23): any participant sets and
//! removes them, and Sideband gives them no meaning beyond showing and finding them. `geo:
//! [lat, lon, zoom]` is the one Sideband reads: the channel's map.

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
/// Sideband's own properties of `_channel.md`: never a channel's own (D23).
pub const OWN_KEYS: &[&str] = &[
    "type",
    "name",
    "topic",
    "archived",
    "created",
    "created_by",
    "updated",
    "updated_by",
    "renamed_from",
    "renamed",
    "geo",
];
/// A property's key is at most this many characters.
const KEY_MAX: usize = 64;
/// A text value is one line of at most this many characters.
const VALUE_MAX: usize = 1000;
/// A list has at most this many items.
const LIST_MAX: usize = 100;
/// A channel has at most this many properties of its own.
const PROPERTIES_MAX: usize = 100;
/// Zoom levels of a map.
const ZOOM_MAX: u8 = 19;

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
    /// The channel's own properties (D23), as VaultDB returns them: text as written, lists as
    /// arrays, maps as objects.
    pub properties: serde_json::Map<String, Value>,
    /// Its map, when `geo` is well formed (otherwise `geo` is among `properties`, to be seen).
    pub geo: Option<Geo>,
}

/// A channel's map (D23): where its centre is and how near.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Geo {
    pub lat: f64,
    pub lon: f64,
    pub zoom: u8,
}

impl Geo {
    /// Checked and normalised: latitude −90…90, longitude wrapped into −180…180, at most 6
    /// decimals (about 10 cm), zoom 0…19.
    pub fn new(lat: f64, lon: f64, zoom: f64) -> Option<Geo> {
        if !(lat.is_finite() && lon.is_finite() && zoom.is_finite()) {
            return None;
        }
        if !(-90.0..=90.0).contains(&lat) || zoom.fract() != 0.0 || !(0.0..=19.0).contains(&zoom) {
            return None;
        }
        let mut lon = (lon + 180.0).rem_euclid(360.0) - 180.0;
        let round = |v: f64| (v * 1e6).round() / 1e6;
        lon = round(lon);
        if lon == 180.0 {
            lon = -180.0;
        }
        Some(Geo {
            lat: round(lat),
            lon: if lon == 0.0 { 0.0 } else { lon },
            zoom: (zoom as u8).min(ZOOM_MAX),
        })
    }

    /// From the property as VaultDB returns it: a list of three numbers written as text.
    fn from_property(v: &Value) -> Option<Geo> {
        let a = v.as_array().filter(|a| a.len() == 3)?;
        let n = |v: &Value| match v {
            Value::String(s) => s.trim().parse::<f64>().ok(),
            Value::Number(n) => n.as_f64(),
            _ => None,
        };
        let (lat, lon, zoom) = (n(&a[0])?, n(&a[1])?, n(&a[2])?);
        // As written, or it isn't a map: a longitude of 190 is a mistake, not −170.
        if !(-180.0..=180.0).contains(&lon) {
            return None;
        }
        Geo::new(lat, lon, zoom)
    }

    pub fn to_json(self) -> Value {
        json!([self.lat, self.lon, self.zoom])
    }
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
    let geo = Geo::from_property(&p["geo"]);
    let properties = p
        .as_object()
        .map(|o| {
            o.iter()
                .filter(|(k, _)| !OWN_KEYS.contains(&k.as_str()) || (*k == "geo" && geo.is_none()))
                .map(|(k, v)| (k.clone(), v.clone()))
                .collect()
        })
        .unwrap_or_default();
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
        properties,
        geo,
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
        "properties": c.properties,
        "geo": c.geo.map(Geo::to_json),
        "map_image": crate::snapshot::url_of(app, &c.name, c.geo),
        "last_seq": app.st.last_seq(&c.name)?,
        "posts": app.st.post_count(&c.name)?,
    }))
}

/// What `GET /api/channels` looks for (D23): `q`, words that must each be in the name, topic,
/// description or a property's value (any case); `prop=key:value`, a property with that value
/// (any case; for a list, one of its items), or `prop=key`, one that is set. All must match.
#[derive(Debug, Default)]
pub struct Search {
    pub words: Vec<String>,
    pub props: Vec<(String, Option<String>)>,
}

impl Search {
    pub fn parse(query: Option<&str>) -> Search {
        let mut s = Search::default();
        for (k, v) in url::form_urlencoded::parse(query.unwrap_or("").as_bytes()) {
            match &*k {
                "q" => s
                    .words
                    .extend(v.split_whitespace().map(|w| w.to_lowercase())),
                "prop" => {
                    let (key, value) = match v.split_once(':') {
                        Some((k, v)) => (k.trim(), Some(v.trim().to_lowercase())),
                        None => (v.trim(), None),
                    };
                    if !key.is_empty() {
                        s.props.push((key.to_string(), value));
                    }
                }
                _ => {}
            }
        }
        s
    }

    fn matches(&self, c: &Channel) -> bool {
        let texts = |v: &Value| -> Vec<String> {
            let mut out = Vec::new();
            texts_of(v, &mut out);
            out.iter().map(|t| t.to_lowercase()).collect()
        };
        let props = Value::Object(c.properties.clone());
        let hay = [
            c.name.to_lowercase(),
            c.topic.to_lowercase(),
            c.description.to_lowercase(),
        ]
        .into_iter()
        .chain(texts(&props))
        .collect::<Vec<_>>();
        self.words
            .iter()
            .all(|w| hay.iter().any(|h| h.contains(w.as_str())))
            && self
                .props
                .iter()
                .all(|(k, want)| match c.properties.get(k) {
                    None => false,
                    Some(v) => match want {
                        None => true,
                        Some(w) => texts(v).iter().any(|t| t.trim() == w),
                    },
                })
    }
}

/// The text in a property's value: itself, or a list's or map's items.
fn texts_of(v: &Value, out: &mut Vec<String>) {
    match v {
        Value::String(s) => out.push(s.clone()),
        Value::Number(n) => out.push(n.to_string()),
        Value::Bool(b) => out.push(b.to_string()),
        Value::Array(a) => a.iter().for_each(|v| texts_of(v, out)),
        Value::Object(o) => o.values().for_each(|v| texts_of(v, out)),
        Value::Null => {}
    }
}

/// How the web client draws channel maps (D23): tiles come from Sideband (`tiles`); `tiles` is
/// empty when maps are off.
fn maps(app: &App) -> Value {
    let m = &app.cfg.maps;
    let tiles = if app.tiles.is_some() {
        "/tiles/{z}/{x}/{y}.png"
    } else {
        ""
    };
    json!({ "tiles": tiles, "attribution": m.attribution,
            "attribution_url": m.attribution_url, "max_zoom": m.max_zoom })
}

/// Every channel, archived ones too: the configured ones in their order, then the rest by
/// name; those that match `search`.
pub fn list(app: &App, search: &Search) -> ApiResult<Value> {
    let mut all = app.channels.read().unwrap().all();
    all.retain(|c| search.matches(c));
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
    Ok(json!({ "channels": out, "maps": maps(app) }))
}

/// How far the caller has read each channel (D27): `{ channel: seq }`, for channels that
/// still exist. A channel missing from it has not been read at all.
pub fn read_marks(app: &App, user_id: &str) -> ApiResult<Value> {
    let chans = app.channels.read().unwrap();
    let mut out = serde_json::Map::new();
    for (c, seq) in app.st.read_marks(user_id)? {
        if chans.get(&c).is_some() {
            out.insert(c, json!(seq));
        }
    }
    Ok(Value::Object(out))
}

/// `POST /api/me/read` (D27): `{ "channels": { name: seq } }`, read up to `seq` in each. A seq
/// past the channel's last is taken as its last; marks only move forward.
pub fn mark_read(
    app: &App,
    user_id: &str,
    marks: &serde_json::Map<String, Value>,
) -> ApiResult<Value> {
    if marks.len() > 10_000 {
        return Err(ApiError::bad("too many channels"));
    }
    app.allow(user_id, "read", app.cfg.limits.reads_per_minute)?;
    let mut rows = Vec::with_capacity(marks.len());
    {
        let chans = app.channels.read().unwrap();
        for (c, v) in marks {
            let seq = v.as_i64().filter(|n| *n >= 0).ok_or_else(|| {
                ApiError::bad(format!("{c}: seq must be a whole number, 0 or more"))
            })?;
            if chans.get(c).is_none() {
                return Err(ApiError::not_found(format!("no such channel: {c}")));
            }
            rows.push((c.clone(), seq));
        }
    }
    for (c, seq) in &mut rows {
        *seq = (*seq).min(app.st.last_seq(c)?);
    }
    app.st.mark_read(user_id, &rows)?;
    read_marks(app, user_id)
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

/// A key a participant may give a property: 1–64 letters, digits, spaces, `_` or `-`, not
/// starting or ending with a space, and none of Sideband's own (in any case).
fn check_key(k: &str) -> ApiResult<()> {
    let n = k.chars().count();
    let ok = (1..=KEY_MAX).contains(&n)
        && k == k.trim()
        && k.chars()
            .all(|c| c.is_alphanumeric() || c == ' ' || c == '_' || c == '-');
    if !ok {
        return Err(ApiError::bad(format!(
            "a property's name is 1 to {KEY_MAX} letters, digits, spaces, '_' or '-'"
        )));
    }
    check_not_own(k)
}

fn check_not_own(k: &str) -> ApiResult<()> {
    if OWN_KEYS.iter().any(|o| o.eq_ignore_ascii_case(k)) {
        return Err(ApiError::bad(format!(
            "{k} is Sideband's own property; it can't be set as one of the channel's"
        )));
    }
    Ok(())
}

/// A value a participant may give a property: text (one line), a number, true or false, or a
/// list of these. Nothing else: no maps, no empty lists inside lists.
fn check_value(v: &Value, in_list: bool) -> ApiResult<()> {
    let bad = |m: String| Err(ApiError::bad(m));
    match v {
        Value::String(s) => {
            if s.chars().count() > VALUE_MAX || s.chars().any(char::is_control) {
                return bad(format!(
                    "a property's text is one line of at most {VALUE_MAX} characters"
                ));
            }
            Ok(())
        }
        Value::Number(n) if n.as_f64().is_some_and(f64::is_finite) => Ok(()),
        Value::Bool(_) => Ok(()),
        Value::Array(a) if !in_list => {
            if a.len() > LIST_MAX {
                return bad(format!("a list has at most {LIST_MAX} items"));
            }
            a.iter().try_for_each(|v| check_value(v, true))
        }
        _ => bad("a property's value is text, a number, true or false, or a list of these".into()),
    }
}

/// The text VaultDB gives back for a value written as `v`, to tell whether it changes anything.
fn as_written(v: &Value) -> Value {
    match v {
        Value::Number(n) => Value::String(n.to_string()),
        Value::Bool(b) => Value::String(b.to_string()),
        Value::Array(a) => Value::Array(a.iter().map(as_written).collect()),
        v => v.clone(),
    }
}

/// Properties to set and remove (D23).
#[derive(Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PropertyChange {
    #[serde(default)]
    pub set: serde_json::Map<String, Value>,
    #[serde(default)]
    pub remove: Vec<String>,
    /// The channel's own keys in the order to show them, all of them, once each. Keys that
    /// move are written again, so each must be in `set` (only there is its type known).
    pub order: Option<Vec<String>>,
}

/// A map's centre and zoom: `[lat, lon, zoom]`.
#[derive(Debug, Deserialize)]
pub struct GeoIn(pub f64, pub f64, pub f64);

/// Present (even as `null`) or absent: `null` removes.
pub fn present<'de, D, T>(d: D) -> Result<Option<T>, D::Error>
where
    D: serde::Deserializer<'de>,
    T: Deserialize<'de>,
{
    T::deserialize(d).map(Some)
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
        properties: Default::default(),
        geo: None,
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
    /// The channel's own properties to set and remove (D23).
    pub properties: Option<PropertyChange>,
    /// Its map: `[lat, lon, zoom]`, or `null` to remove it.
    #[serde(default, deserialize_with = "present")]
    pub geo: Option<Option<GeoIn>>,
}

/// Change a channel's topic, description, properties or map, or archive it or bring it back.
pub async fn change(app: &App, m: &Member, name: &str, i: ChannelChange) -> ApiResult<Value> {
    if !app.has_channel(name) {
        return Err(ApiError::not_found("no such channel"));
    }
    let props = i.properties.unwrap_or_default();
    for k in &props.remove {
        check_not_own(k)?;
        if props.set.contains_key(k) {
            return Err(ApiError::bad(format!("{k} is both set and removed")));
        }
    }
    for v in props.set.values() {
        check_value(v, false)?;
    }
    let geo = match i.geo {
        None => None,
        Some(None) => Some(None),
        Some(Some(GeoIn(lat, lon, zoom))) => {
            Some(Some(Geo::new(lat, lon, zoom).ok_or_else(|| {
                ApiError::bad("geo is [latitude −90…90, longitude, zoom 0…19 (a whole number)]")
            })?))
        }
    };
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
    // The channel's own properties: keys already there may keep their form (written in
    // Obsidian); new ones are checked. Only what changes is written.
    let mut remove: Vec<String> = Vec::new();
    let mut what_props = 0;
    for (k, v) in &props.set {
        match now_.properties.get(k) {
            Some(cur) if *cur == as_written(v) => continue,
            Some(_) => check_not_own(k)?,
            None => check_key(k)?,
        }
        set.insert(k.clone(), v.clone());
        what_props += 1;
    }
    for k in &props.remove {
        if now_.properties.contains_key(k) && !remove.contains(k) {
            remove.push(k.clone());
            what_props += 1;
        }
    }
    // The keys the channel will have: what it has, plus what is set, less what is removed.
    let mut keys: std::collections::BTreeSet<&str> =
        now_.properties.keys().map(String::as_str).collect();
    keys.extend(props.set.keys().map(String::as_str));
    for k in &remove {
        keys.remove(k.as_str());
    }
    if keys.len() > PROPERTIES_MAX {
        return Err(ApiError::bad(format!(
            "a channel has at most {PROPERTIES_MAX} properties of its own"
        )));
    }
    // A new order: the keys up to the first out of place stay; those from there on are
    // removed and set again, in order, so VaultDB adds them at the end (`moved`).
    let mut moved = serde_json::Map::new();
    if let Some(order) = &props.order {
        let wanted: std::collections::BTreeSet<&str> = order.iter().map(String::as_str).collect();
        if wanted.len() != order.len() || wanted != keys {
            return Err(ApiError::bad(
                "order lists each of the channel's own properties once, after the change",
            ));
        }
        // The order VaultDB would leave: the keys there, less those removed, then new ones.
        let natural: Vec<&str> = now_
            .properties
            .keys()
            .map(String::as_str)
            .filter(|k| !remove.iter().any(|r| r == k))
            .chain(
                props
                    .set
                    .keys()
                    .map(String::as_str)
                    .filter(|k| !now_.properties.contains_key(*k)),
            )
            .collect();
        let kept = natural
            .iter()
            .zip(order)
            .take_while(|(a, b)| **a == b.as_str())
            .count();
        for k in &order[kept..] {
            // Kept as written (a nested map from Obsidian): it can't be written again.
            let kept_as_is = |v: &Value| match v {
                Value::String(_) => false,
                Value::Array(a) => !a.iter().all(Value::is_string),
                _ => true,
            };
            if now_.properties.get(k).is_some_and(kept_as_is) {
                return Err(ApiError::bad(format!(
                    "{k} is kept as it was written elsewhere: it can't be moved here"
                )));
            }
            let v = props
                .set
                .get(k)
                .ok_or_else(|| ApiError::bad(format!("to move {k}, give its value in set")))?;
            set.remove(k);
            moved.insert(k.clone(), v.clone());
        }
        if !moved.is_empty() {
            what_props += 1;
        }
    }
    let mut what_geo = None;
    match geo {
        Some(Some(g)) if now_.geo != Some(g) => {
            set.insert("geo".into(), g.to_json());
            what_geo = Some("map");
        }
        Some(None) if now_.geo.is_some() || now_.properties.contains_key("geo") => {
            remove.push("geo".into());
            what_geo = Some("map removed");
        }
        _ => {}
    }
    let new_description = description.filter(|d| *d != now_.description);
    if set.is_empty() && remove.is_empty() && moved.is_empty() && new_description.is_none() {
        let mut v = to_json(app, &now_)?;
        v["changed"] = json!(false);
        return Ok(v);
    }
    set.insert("updated".into(), json!(now()));
    set.insert("updated_by".into(), json!(m.handle));

    // The properties first: the rest of the frontmatter stays byte for byte.
    let mut args = json!({ "path": path, "expected_revision": now_.revision, "set": set });
    if !remove.is_empty() {
        args["remove"] = json!(remove);
    }
    let revision = if moved.is_empty() {
        let Some(r) = crate::scratchpad::write(app, &path, "update_properties", args).await? else {
            return Err(changed(reload(app, name).await?)?);
        };
        r["revision"].clone()
    } else {
        // Moved keys: removed in the first step (with the rest of the change), set again in
        // the second, so they come last in the order given. One batch: all or nothing.
        let out: Vec<&String> = moved
            .keys()
            .filter(|k| now_.properties.contains_key(*k))
            .collect();
        let first = args["remove"].as_array().cloned().unwrap_or_default();
        args["remove"] = json!(
            first
                .into_iter()
                .chain(out.iter().map(|k| json!(k)))
                .collect::<Vec<_>>()
        );
        if args["remove"].as_array().is_some_and(Vec::is_empty) {
            args.as_object_mut().unwrap().remove("remove");
        }
        args["op"] = json!("update_properties");
        let steps = json!([args, { "op": "update_properties", "path": path, "set": moved }]);
        let Some(r) = crate::scratchpad::write_batch(app, &[&path], steps).await? else {
            return Err(changed(reload(app, name).await?)?);
        };
        r["files"][0]["revision"].clone()
    };
    // Then the description, the body, after the frontmatter as it is on disk.
    if let Some(d) = new_description {
        let rev = revision.as_str().unwrap_or_default();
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
        (what_props > 0).then_some("properties"),
        what_geo,
    ]
    .into_iter()
    .flatten()
    .collect();
    tracing::info!("{} changed channel {name}: {}", m.handle, what.join(", "));
    if what_geo.is_some() {
        app.redraw_map(name);
    }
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

    #[test]
    fn own_properties_and_maps() {
        let n = json!({
            "path": "Channels/plaza/_channel.md", "revision": "blake3:1",
            "properties": { "type": "sideband-channel", "topic": "Plaza Norte",
                            "holding": "Grupo Andes", "gla_m2": "48000",
                            "phones": ["+34 1", "+34 2"],
                            "geo": ["40.4168", "-3.7038", "15"] },
            "body": ""
        });
        let c = from_note(&n).unwrap();
        assert_eq!(
            c.geo,
            Some(Geo {
                lat: 40.4168,
                lon: -3.7038,
                zoom: 15
            })
        );
        let keys: Vec<&str> = c.properties.keys().map(String::as_str).collect();
        assert_eq!(
            keys,
            ["holding", "gla_m2", "phones"],
            "in the order written"
        );

        // A geo that isn't a map stays a property, to be seen and fixed.
        for bad in [
            json!(["95", "0", "3"]),
            json!(["0", "190", "3"]),
            json!(["0", "0", "3.5"]),
            json!(["0", "0"]),
            json!("40, -3"),
        ] {
            let mut b = n.clone();
            b["properties"]["geo"] = bad.clone();
            let c = from_note(&b).unwrap();
            assert_eq!(c.geo, None, "{bad}");
            assert_eq!(c.properties["geo"], bad);
        }
    }

    #[test]
    fn geo_is_checked_and_normalised() {
        let g = Geo::new(40.41680049, 183.5, 12.0).unwrap();
        assert_eq!((g.lat, g.lon, g.zoom), (40.4168, -176.5, 12));
        assert_eq!(Geo::new(0.0, 180.0, 0.0).unwrap().lon, -180.0);
        assert_eq!(Geo::new(0.0, -540.0, 0.0).unwrap().lon, -180.0);
        assert!(Geo::new(90.5, 0.0, 3.0).is_none());
        assert!(Geo::new(0.0, 0.0, 20.0).is_none());
        assert!(Geo::new(0.0, 0.0, 2.5).is_none());
        assert!(Geo::new(f64::NAN, 0.0, 2.0).is_none());
        assert_eq!(g.to_json(), json!([40.4168, -176.5, 12]));
    }

    #[test]
    fn keys_and_values() {
        for ok in ["holding", "Contact email", "gla_m2", "teléfono", "a-b"] {
            assert!(check_key(ok).is_ok(), "{ok}");
        }
        let long = "k".repeat(65);
        for bad in [
            "",
            " x",
            "x ",
            "a.b",
            "a:b",
            "Topic",
            "GEO",
            "created_by",
            &long,
        ] {
            assert!(check_key(bad).is_err(), "{bad}");
        }
        for ok in [
            json!("x"),
            json!(48000),
            json!(1.5),
            json!(true),
            json!(["a", 2, false]),
        ] {
            assert!(check_value(&ok, false).is_ok(), "{ok}");
        }
        for bad in [json!(null), json!({"a": 1}), json!([["a"]]), json!("a\nb")] {
            assert!(check_value(&bad, false).is_err(), "{bad}");
        }
        assert_eq!(as_written(&json!([48000, true])), json!(["48000", "true"]));
    }

    #[test]
    fn search() {
        let n = json!({
            "path": "Channels/plaza-norte/_channel.md", "revision": "blake3:1",
            "properties": { "type": "sideband-channel", "topic": "Weekly operations",
                            "holding": "Grupo Andes", "brands": ["Zara", "Mango"] },
            "body": "The mall in the north."
        });
        let c = from_note(&n).unwrap();
        let m = |q: &str| Search::parse(Some(q)).matches(&c);
        assert!(m(""));
        assert!(m("q=andes"));
        assert!(m("q=north+weekly"));
        assert!(m("q=plaza"));
        assert!(!m("q=andes+south"));
        assert!(m("prop=holding:grupo%20andes"));
        assert!(m("prop=brands:mango&prop=holding"));
        assert!(!m("prop=holding:andes"));
        assert!(!m("prop=owner"));
        assert!(
            !m("prop=topic"),
            "Sideband's own properties aren't the channel's"
        );
    }
}

//! Push notifications (D35): a new post shown on the devices people turned them on for, through
//! their browsers' push services (Web Push: RFC 8030, 8291, 8292).
//!
//! An optional adapter over what everyone can read anyway (C23): a notification asks for
//! nothing (C24), and one that is lost is not sent again. Agents have `wait_for_posts`.
//!
//! A post opens a window for its channel (`delay_seconds`). When it closes, each device gets at
//! most one message with the window's posts that are news to its owner: by someone else, not
//! read meanwhile, in a channel not muted, and within the device's scope. What a post says is
//! read then, so one deleted or moved at once is never shown.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::Duration;

use anyhow::Context;
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD as B64;
use futures_util::StreamExt;
use serde::Deserialize;
use serde_json::{Value, json};
use tokio::sync::mpsc;
use web_push_native::jwt_simple::algorithms::{ECDSAP256PublicKeyLike, ES256KeyPair};
use web_push_native::{Auth, WebPushBuilder, p256};

use crate::app::{ApiError, ApiResult, App, Shared, now};
use crate::config::PushConfig;
use crate::identity::Kind;
use crate::participants::Member;
use crate::state::{PushDevice, State};

/// Where the state keeps the key that signs messages: devices accept only its messages.
const KEY: &str = "push_key";
const SCOPES: &[&str] = &["all", "mine"];
const DEVICES_EACH: usize = 20;
const CHANGES_PER_MINUTE: u32 = 60;
/// Posts told about in one message, and the characters of each: a message holds 3993 bytes.
const LINES: usize = 4;
const LINE_CHARS: usize = 160;
/// How long a push service keeps a message for a device that is off (and the signature lasts).
const KEPT: Duration = Duration::from_secs(12 * 3600);
const RETRIES: [u64; 2] = [5, 30];

struct New {
    channel: String,
    seq: i64,
    id: String,
}

pub struct Push {
    key: ES256KeyPair,
    /// The key's public half, as browsers want it.
    public: String,
    http: reqwest::Client,
    tx: mpsc::UnboundedSender<New>,
    rx: Mutex<Option<mpsc::UnboundedReceiver<New>>>,
}

impl Push {
    /// None when notifications are off. The key is made the first time.
    pub fn new(cfg: &PushConfig, st: &State) -> anyhow::Result<Option<Push>> {
        if !cfg.enabled {
            return Ok(None);
        }
        let key = match st.get_meta(KEY)? {
            Some(k) => ES256KeyPair::from_bytes(&B64.decode(k).context("the key")?)
                .map_err(|e| anyhow::anyhow!("the key: {e}"))?,
            None => {
                let k = ES256KeyPair::generate();
                st.set_meta(KEY, &B64.encode(k.to_bytes()))?;
                k
            }
        };
        let public = B64.encode(key.public_key().public_key().to_bytes_uncompressed());
        let (tx, rx) = mpsc::unbounded_channel();
        Ok(Some(Push {
            key,
            public,
            // Only to the services allowed: a redirect could lead anywhere.
            http: reqwest::Client::builder()
                .redirect(reqwest::redirect::Policy::none())
                .connect_timeout(Duration::from_secs(5))
                .timeout(Duration::from_secs(20))
                .build()?,
            tx,
            rx: Mutex::new(Some(rx)),
        }))
    }

    /// A new post: devices hear of it a little later. Never waits.
    pub fn published(&self, channel: &str, seq: i64, id: &str) {
        let _ = self.tx.send(New {
            channel: channel.into(),
            seq,
            id: id.into(),
        });
    }
}

// --- the API --------------------------------------------------------------------

#[derive(Deserialize)]
pub struct DeviceInput {
    pub endpoint: String,
    pub keys: Keys,
    #[serde(default = "all")]
    pub scope: String,
    #[serde(default = "english")]
    pub language: String,
}

#[derive(Deserialize)]
pub struct Keys {
    pub p256dh: String,
    pub auth: String,
}

#[derive(Deserialize)]
pub struct EndpointInput {
    pub endpoint: String,
}

#[derive(Deserialize)]
pub struct MuteInput {
    pub channel: String,
    pub muted: bool,
}

fn all() -> String {
    "all".into()
}
fn english() -> String {
    "en".into()
}

/// `GET /api/me/push`: the key to subscribe with (null when off), and the channels you muted.
pub fn settings(app: &App, m: &Member) -> ApiResult<Value> {
    let muted = app.st.push_muted(&m.caller.user_id)?;
    let key = match (&app.push, &m.caller.kind) {
        (Some(p), Kind::Person) => Some(&p.public),
        _ => None,
    };
    Ok(json!({ "key": key, "muted": muted }))
}

/// `PUT /api/me/push`: notify this device, or keep notifying it.
pub fn save_device(app: &App, m: &Member, i: DeviceInput) -> ApiResult<Value> {
    if app.push.is_none() {
        return Err(ApiError::new(409, "push_off", "notifications are off here"));
    }
    if m.caller.kind != Kind::Person {
        return Err(ApiError::new(
            403,
            "people_only",
            "notifications are for people; agents wait with wait_for_posts",
        ));
    }
    app.allow(&m.caller.user_id, "push", CHANGES_PER_MINUTE)?;
    if !allowed(&app.cfg.push.services, &i.endpoint) {
        let host = url::Url::parse(&i.endpoint)
            .ok()
            .and_then(|u| u.host_str().map(String::from));
        tracing::warn!("a device of an unknown push service: {host:?} ([push] services)");
        return Err(ApiError::bad(
            "this browser's push service isn't one Sideband sends to",
        ));
    }
    if !SCOPES.contains(&i.scope.as_str()) {
        return Err(ApiError::bad("scope is all or mine"));
    }
    if !crate::participants::LANGUAGES.contains(&i.language.as_str()) {
        return Err(ApiError::bad("language is en or es"));
    }
    keys(&i.keys.p256dh, &i.keys.auth).map_err(|_| ApiError::bad("bad keys"))?;
    let d = PushDevice {
        endpoint: i.endpoint,
        user_id: m.caller.user_id.clone(),
        session_id: m.caller.session_id.clone(),
        p256dh: i.keys.p256dh,
        auth: i.keys.auth,
        scope: i.scope,
        language: i.language,
        seen: now(),
    };
    app.st.save_push_device(&d, DEVICES_EACH)?;
    Ok(json!({ "ok": true, "scope": d.scope }))
}

/// `PUT /api/me/push/muted`: no notifications from a channel, on any of your devices.
pub fn mute(app: &App, m: &Member, i: MuteInput) -> ApiResult<Value> {
    app.allow(&m.caller.user_id, "push", CHANGES_PER_MINUTE)?;
    if i.muted && !app.has_channel(&i.channel) {
        return Err(ApiError::not_found("no such channel"));
    }
    app.st
        .set_push_muted(&m.caller.user_id, &i.channel, i.muted)?;
    Ok(json!({ "muted": app.st.push_muted(&m.caller.user_id)? }))
}

/// Whether Sideband may send to `endpoint`. It comes from a client, so without this anyone
/// could have the server make requests to any address, its own network's included.
fn allowed(services: &[String], endpoint: &str) -> bool {
    let Ok(u) = url::Url::parse(endpoint) else {
        return false;
    };
    if endpoint.len() > 2000 || !u.username().is_empty() || u.password().is_some() {
        return false;
    }
    let host = u.host_str().unwrap_or("");
    services.iter().any(|s| {
        if s.starts_with("http://127.0.0.1:") {
            return u.origin().ascii_serialization() == *s;
        }
        u.scheme() == "https"
            && u.port().is_none()
            && if s.starts_with('.') {
                host.ends_with(s.as_str())
            } else {
                host == s
            }
    })
}

fn keys(p256dh: &str, auth: &str) -> anyhow::Result<(p256::PublicKey, Auth)> {
    let k = p256::PublicKey::from_sec1_bytes(&B64.decode(p256dh.trim_end_matches('='))?)
        .map_err(|_| anyhow::anyhow!("not a P-256 key"))?;
    let a = B64.decode(auth.trim_end_matches('='))?;
    let a = Auth::try_from(a.as_slice()).context("16 bytes")?;
    Ok((k, a))
}

// --- sending --------------------------------------------------------------------

/// Gather each channel's new posts for `delay_seconds`, then notify.
pub async fn run(app: Shared) {
    let Some(mut rx) = app.push.as_ref().and_then(|p| p.rx.lock().unwrap().take()) else {
        return;
    };
    let delay = Duration::from_secs(app.cfg.push.delay_seconds.into());
    let (closed_tx, mut closed) = mpsc::unbounded_channel::<String>();
    let mut open: HashMap<String, Vec<New>> = HashMap::new();
    loop {
        tokio::select! {
            n = rx.recv() => {
                let Some(n) = n else { return };
                let posts = open.entry(n.channel.clone()).or_default();
                if posts.is_empty() {
                    let (tx, ch) = (closed_tx.clone(), n.channel.clone());
                    tokio::spawn(async move {
                        tokio::time::sleep(delay).await;
                        let _ = tx.send(ch);
                    });
                }
                posts.push(n);
            }
            Some(ch) = closed.recv() => {
                let Some(posts) = open.remove(&ch) else { continue };
                let app = app.clone();
                tokio::spawn(async move {
                    if let Err(e) = notify(&app, &ch, &posts).await {
                        tracing::warn!("notifying of posts in {ch}: {e:#}");
                    }
                });
            }
        }
    }
}

/// What a notification says of a post, and whom it is for.
struct News {
    seq: i64,
    id: String,
    author: String,
    text: String,
    /// Handles mentioned, and the author it replies to.
    to: Vec<String>,
}

async fn notify(app: &App, channel: &str, posts: &[New]) -> anyhow::Result<()> {
    let cutoff = chrono::Utc::now() - chrono::Duration::days(app.cfg.push.keep_days.into());
    app.st
        .drop_stale_push_devices(&cutoff.format("%Y-%m-%dT%H:%M:%SZ").to_string())?;
    let devices = app.st.push_devices()?;
    if devices.is_empty() {
        return Ok(());
    }
    let mut news = vec![];
    for p in posts {
        match read(app, channel, p).await {
            Ok(Some(n)) => news.push(n),
            Ok(None) => {}
            Err(e) => tracing::warn!("notifying of {channel} seq {}: {}", p.seq, e.message),
        }
    }
    let mut out = vec![];
    for d in devices {
        if let Some(v) = message(app, channel, &news, &d)? {
            out.push((d, v.to_string()));
        }
    }
    futures_util::stream::iter(out)
        .for_each_concurrent(8, |(d, body)| async move {
            if let Err(e) = send(app, &d, body).await {
                // Without the endpoint, which is as good as a password to it.
                tracing::warn!("notifying a device of {}: {e:#}", d.user_id);
            }
        })
        .await;
    Ok(())
}

/// The post as it is now; None when it was deleted, or moved to another channel.
async fn read(app: &App, channel: &str, p: &New) -> ApiResult<Option<News>> {
    let v = crate::posts::get(app, &p.id).await?;
    if v["channel"] != channel || !v["deleted"].is_null() {
        return Ok(None);
    }
    let mut to: Vec<String> = v["mentions"]
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|h| h.as_str().map(String::from))
                .collect()
        })
        .unwrap_or_default();
    if let Some(r) = v["reply_to"].as_str()
        && let Ok(r) = crate::posts::get(app, r).await
        && let Some(a) = r["author"].as_str()
    {
        to.push(a.to_string());
    }
    let text = match v["summary"].as_str() {
        Some(s) => clip(s),
        None => clip(&plain(v["body"].as_str().unwrap_or(""))),
    };
    Ok(Some(News {
        seq: p.seq,
        id: p.id.clone(),
        author: v["author"].as_str().unwrap_or("").to_string(),
        text,
        to,
    }))
}

/// The message for one device, for the client's service worker (web/public/assets/sw.js); None
/// when nothing is news to its owner.
fn message(
    app: &App,
    channel: &str,
    news: &[News],
    d: &PushDevice,
) -> anyhow::Result<Option<Value>> {
    let Some(who) = app.people.read().unwrap().by_user(&d.user_id).cloned() else {
        return Ok(None);
    };
    if app.st.push_muted(&d.user_id)?.iter().any(|c| c == channel) {
        return Ok(None);
    }
    let read = app
        .st
        .read_marks(&d.user_id)?
        .into_iter()
        .find(|(c, _)| c == channel)
        .map_or(0, |(_, seq)| seq);
    let mine: Vec<&News> = news
        .iter()
        .filter(|n| n.author != who.handle && n.seq > read)
        .filter(|n| d.scope == "all" || n.to.contains(&who.handle))
        .collect();
    let Some(first) = mine.first() else {
        return Ok(None);
    };
    let shown = who
        .channel_layout
        .channels
        .get(channel)
        .and_then(|e| e.name.clone())
        .unwrap_or_else(|| channel.to_string());
    Ok(Some(json!({
        "channel": channel,
        "name": shown,
        "language": who.language.as_ref().unwrap_or(&d.language),
        // Earlier notifications of posts up to here are settled.
        "read": read,
        // The first of them is what a touch opens: one reads on from there.
        "first": { "id": first.id, "seq": first.seq },
        "count": mine.len(),
        "posts": mine[mine.len().saturating_sub(LINES)..].iter().map(|n| json!({
            "seq": n.seq, "id": n.id, "author": n.author, "text": n.text })).collect::<Vec<_>>(),
    })))
}

/// Send one message, trying again if its push service is busy or can't be reached; a device it
/// says is gone is forgotten.
async fn send(app: &App, d: &PushDevice, body: String) -> anyhow::Result<()> {
    let p = app.push.as_ref().context("off")?;
    // The services allowed may have changed since the device was added.
    anyhow::ensure!(
        allowed(&app.cfg.push.services, &d.endpoint),
        "its push service isn't allowed any more"
    );
    let (key, auth) = keys(&d.p256dh, &d.auth)?;
    let builder = WebPushBuilder::new(d.endpoint.parse()?, key, auth)
        .with_valid_duration(KEPT)
        .with_vapid(&p.key, &app.cfg.push.contact);
    let mut tries = RETRIES.iter();
    loop {
        let mut req = builder
            .build(body.as_bytes())
            .map_err(|e| anyhow::anyhow!("{e}"))?;
        // A phone asleep is woken for it, as for any message.
        req.headers_mut()
            .insert("urgency", "high".parse().expect("a header value"));
        let failed = match p.http.execute(req.try_into()?).await {
            Ok(r) if r.status().is_success() => return Ok(()),
            Ok(r) if matches!(r.status().as_u16(), 404 | 410) => {
                app.st.drop_push_device(&d.endpoint, None)?;
                tracing::info!("a device of {} is gone", d.user_id);
                return Ok(());
            }
            Ok(r) if r.status().as_u16() == 429 || r.status().is_server_error() => {
                format!("its push service answered {}", r.status())
            }
            Ok(r) => {
                let status = r.status();
                let why: String = r
                    .text()
                    .await
                    .unwrap_or_default()
                    .chars()
                    .take(200)
                    .collect();
                anyhow::bail!("its push service answered {status}: {why:?}");
            }
            Err(e) => format!("{}", e.without_url()),
        };
        match tries.next() {
            Some(s) => tokio::time::sleep(Duration::from_secs(*s)).await,
            None => anyhow::bail!("{failed}"),
        }
    }
}

/// Markdown as plain words: its text and code, without marks or addresses.
fn plain(md: &str) -> String {
    use pulldown_cmark::{Event, Parser};
    let mut out = String::new();
    for e in Parser::new(md) {
        match e {
            Event::Text(t) | Event::Code(t) => out.push_str(&t),
            Event::SoftBreak | Event::HardBreak | Event::End(_) => out.push(' '),
            _ => {}
        }
        if out.len() > LINE_CHARS * 8 {
            break;
        }
    }
    out.replace(" .", ".").replace(" ,", ",")
}

/// One line of at most `LINE_CHARS` characters.
fn clip(s: &str) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= LINE_CHARS {
        return s;
    }
    let mut c: String = s.chars().take(LINE_CHARS - 1).collect();
    c.truncate(c.trim_end().len());
    c + "…"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_push_services_are_sent_to() {
        let mut s = PushConfig::default().services;
        for ok in [
            "https://fcm.googleapis.com/fcm/send/abc",
            "https://updates.push.services.mozilla.com/wpush/v2/abc",
            "https://web.push.apple.com/abc",
            "https://wns2-am3p.notify.windows.com/w/?token=abc",
        ] {
            assert!(allowed(&s, ok), "{ok}");
        }
        for bad in [
            "http://fcm.googleapis.com/x",
            "https://fcm.googleapis.com:8443/x",
            "https://fcm.googleapis.com.evil.example/x",
            "https://evilpush.apple.com/x",
            "https://user@fcm.googleapis.com/x",
            "https://127.0.0.1/x",
            "http://127.0.0.1:8080/x",
            "file:///etc/passwd",
            "x",
        ] {
            assert!(!allowed(&s, bad), "{bad}");
        }
        s.push("http://127.0.0.1:8080".into());
        assert!(allowed(&s, "http://127.0.0.1:8080/x"));
        assert!(!allowed(&s, "http://127.0.0.1:80801/x"));
        assert!(!allowed(&s, "http://127.0.0.1:8080@evil.example/x"));
    }

    #[test]
    fn a_line_is_short_and_plain() {
        assert_eq!(
            clip(&plain(
                "# Done\n\nThe **board** view is in [views](https://x.example), `a_b`."
            )),
            "Done The board view is in views, a_b."
        );
        let long = clip(&"ñandú ".repeat(100));
        assert!(long.chars().count() <= LINE_CHARS && long.ends_with('…'));
    }
}

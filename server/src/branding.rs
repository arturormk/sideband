//! This Sideband's name and icon as an installed app (D39): what tells several apart.
//!
//! An administrator (D36) sets them in the web client. They live in the vault: the name in the
//! frontmatter of `Sideband/app.md`, the icon in `Sideband/icon.png`, both editable in Obsidian
//! too and followed from `changes`. Browsers read them from the web app manifest and the page's
//! head. The tab's icon stays Sideband's.
//!
//! Browsers fetch a manifest and its icons without cookies, so both are served under
//! `/assets/`, which LoginProxy leaves open: the name and icon can be seen without signing in.

use std::io::Cursor;

use axum::body::Bytes;
use axum::extract::{Query, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use base64::Engine;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::app::{ApiError, ApiResult, App, Event, Shared, now};
use crate::participants::Member;

pub const DEFAULT_NAME: &str = "Sideband";
pub const NOTE: &str = "Sideband/app.md";
pub const ICON: &str = "Sideband/icon.png";
const TYPE: &str = "sideband-app";
/// A name is one line of at most this many characters.
const NAME_MAX: usize = 45;
/// An icon is a square PNG, its side within these (Chrome wants at least 144 to install an
/// app; 512 is what the web client sends).
const SIDE: std::ops::RangeInclusive<u32> = 144..=1024;
/// An icon's file is at most this many bytes.
pub const ICON_MAX: usize = 2 << 20;

#[derive(Debug, Clone, Default)]
pub struct Branding {
    pub name: Option<String>,
    pub icon: Option<Icon>,
}

#[derive(Debug, Clone)]
pub struct Icon {
    png: Bytes,
    side: u32,
    /// Part of its URL: browsers notice a new icon by its address.
    version: String,
}

impl Icon {
    fn url(&self) -> String {
        format!("/assets/app-icon.png?v={}", self.version)
    }
}

impl Branding {
    fn name(&self) -> &str {
        self.name.as_deref().unwrap_or(DEFAULT_NAME)
    }

    pub fn to_value(&self) -> Value {
        json!({
            "name": self.name(),
            "default_name": self.name.is_none(),
            "icon": self.icon.as_ref().map(Icon::url),
        })
    }

    /// The web client's manifest, with this name and icon.
    fn apply_to_manifest(&self, m: &mut Value) {
        if let Some(n) = &self.name {
            m["name"] = json!(n);
            m["short_name"] = json!(n);
        }
        if let Some(i) = &self.icon {
            // Not `maskable`: a system that crops icons to its own shape would cut into it.
            m["icons"] = json!([{
                "src": i.url(),
                "sizes": format!("{0}x{0}", i.side),
                "type": "image/png",
            }]);
        }
    }

    /// The page's title and, for iPhones and iPads, the Home Screen's name and icon.
    pub fn apply_to_page(&self, html: String) -> String {
        let mut html = html;
        if let Some(n) = &self.name {
            let n = escape(n);
            html = html
                .replace("<title>Sideband</title>", &format!("<title>{n}</title>"))
                .replace(
                    r#"name="apple-mobile-web-app-title" content="Sideband""#,
                    &format!(r#"name="apple-mobile-web-app-title" content="{n}""#),
                );
        }
        if let Some(i) = &self.icon {
            html = html.replace(
                r#"rel="apple-touch-icon" href="/assets/icon-180.png""#,
                &format!(r#"rel="apple-touch-icon" href="{}""#, i.url()),
            );
        }
        html
    }
}

fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn check_name(n: &str) -> Result<(), String> {
    if n.is_empty() || n.chars().count() > NAME_MAX || n.chars().any(char::is_control) {
        return Err(format!(
            "the app's name is one line of 1 to {NAME_MAX} characters"
        ));
    }
    Ok(())
}

/// The side of a well-formed square PNG of an accepted size.
fn check_icon(b: &[u8]) -> Result<u32, String> {
    if b.len() > ICON_MAX {
        return Err(format!("the icon is over {} MiB", ICON_MAX >> 20));
    }
    let bad = |_| "the icon isn't a readable PNG image".to_string();
    let mut r = png::Decoder::new(Cursor::new(b)).read_info().map_err(bad)?;
    let (w, h) = (r.info().width, r.info().height);
    if w != h || !SIDE.contains(&w) {
        return Err(format!(
            "the icon is {w} × {h} px; it must be square, {} to {} px a side (512 is best)",
            SIDE.start(),
            SIDE.end()
        ));
    }
    while r.next_row().map_err(bad)?.is_some() {}
    Ok(w)
}

/// Read both from the vault again. What isn't well formed is left out, with a warning:
/// Sideband's own is used instead.
pub async fn load(app: &App) -> anyhow::Result<()> {
    let _one = app.branding_lock.lock().await;
    load_locked(app).await
}

async fn load_locked(app: &App) -> anyhow::Result<()> {
    let name = app
        .db
        .read_note(NOTE)
        .await?
        .and_then(|n| {
            n["properties"]["name"]
                .as_str()
                .map(|s| s.trim().to_string())
        })
        .filter(|n| match check_name(n) {
            Ok(()) => true,
            Err(e) => {
                tracing::warn!("{NOTE}: {e}; ignored");
                false
            }
        });
    let icon = match read_icon(app).await? {
        None => None,
        Some(png) => match check_icon(&png) {
            Ok(side) => Some(Icon {
                version: version(&png),
                png,
                side,
            }),
            Err(e) => {
                tracing::warn!("{ICON}: {e}; ignored");
                None
            }
        },
    };
    *app.branding.write().unwrap() = Branding { name, icon };
    Ok(())
}

async fn read_icon(app: &App) -> anyhow::Result<Option<Bytes>> {
    let url = app.db.file_url(ICON);
    let r = app
        .db
        .send_authed(|t| app.db.http().get(url.clone()).bearer_auth(t))
        .await?;
    if r.status().as_u16() == 404 {
        return Ok(None);
    }
    let r = r.error_for_status()?;
    if r.content_length().is_none_or(|n| n > ICON_MAX as u64) {
        tracing::warn!("{ICON}: over {} MiB; ignored", ICON_MAX >> 20);
        return Ok(None);
    }
    Ok(Some(r.bytes().await?))
}

/// Tells one icon from another (FNV-1a); nothing depends on it being hard to forge.
fn version(b: &[u8]) -> String {
    let h = b.iter().fold(0xcbf2_9ce4_8422_2325_u64, |h, x| {
        (h ^ u64::from(*x)).wrapping_mul(0x100_0000_01b3)
    });
    format!("{h:016x}")
}

/// Only an administrator (D36) may change them.
fn allowed(app: &App, m: &Member) -> ApiResult<()> {
    if !app.cfg.is_admin(&m.caller) {
        return Err(ApiError::new(
            403,
            "not_admin",
            "only an administrator can change the app's name and icon",
        ));
    }
    app.allow(&m.handle, "app", 30)
}

fn changing() -> ApiError {
    ApiError::new(
        409,
        "changed",
        "it keeps changing in the vault; try again in a moment",
    )
}

/// The change is in the vault: read it back and tell everyone.
async fn changed(app: &App, m: &Member, what: &str) -> ApiResult<Value> {
    load_locked(app).await?;
    tracing::info!("{} changed the app's {what}", m.handle);
    app.emit(Event::App);
    Ok(app.branding.read().unwrap().to_value())
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NameInput {
    /// Empty: Sideband's own name again.
    pub name: String,
}

pub async fn set_name(app: &App, m: &Member, i: NameInput) -> ApiResult<Value> {
    allowed(app, m)?;
    let name = i.name.trim();
    if !name.is_empty() {
        check_name(name).map_err(ApiError::bad)?;
    }
    let _one = app.branding_lock.lock().await;
    // Someone may be editing the note in Obsidian: retry on their newer revision, since only
    // these properties change.
    for _ in 0..3 {
        let mut set = json!({ "type": TYPE, "updated": now(), "updated_by": m.handle });
        let note = app.db.read_note(NOTE).await?;
        let (op, args) = match note {
            None if name.is_empty() => return changed(app, m, "name").await,
            None => {
                set["name"] = json!(name);
                let body = "This Sideband's name as an installed app and in browser tabs. \
                            Its icon is `icon.png`, beside this note.\n";
                (
                    "create_note",
                    json!({ "path": NOTE, "properties": set, "body": body }),
                )
            }
            Some(n) => {
                let mut args = json!({ "path": NOTE, "expected_revision": n["revision"] });
                if !name.is_empty() {
                    set["name"] = json!(name);
                } else if n["properties"].get("name").is_some() {
                    args["remove"] = json!(["name"]);
                }
                args["set"] = set;
                ("update_properties", args)
            }
        };
        if crate::scratchpad::write(app, NOTE, op, args)
            .await?
            .is_some()
        {
            return changed(app, m, "name").await;
        }
    }
    Err(changing())
}

async fn icon_revision(app: &App) -> ApiResult<Option<String>> {
    Ok(app
        .db
        .read_note(ICON)
        .await?
        .and_then(|n| n["revision"].as_str().map(str::to_string)))
}

pub async fn set_icon(app: &App, m: &Member, png: Bytes) -> ApiResult<Value> {
    allowed(app, m)?;
    check_icon(&png).map_err(ApiError::bad)?;
    let _one = app.branding_lock.lock().await;
    let content = base64::engine::general_purpose::STANDARD.encode(&png);
    for _ in 0..3 {
        // The same picture again: VaultDB refuses a replacement that changes nothing.
        if read_icon(app).await?.is_some_and(|b| b == png) {
            return changed(app, m, "icon").await;
        }
        let mut args = json!({ "path": ICON, "content_base64": content });
        let op = match icon_revision(app).await? {
            Some(rev) => {
                args["expected_revision"] = json!(rev);
                "replace_file"
            }
            None => "attach_file",
        };
        if crate::scratchpad::write(app, ICON, op, args)
            .await?
            .is_some()
        {
            return changed(app, m, "icon").await;
        }
    }
    Err(changing())
}

/// Sideband's own icon again. The one there goes to the vault's trash.
pub async fn remove_icon(app: &App, m: &Member) -> ApiResult<Value> {
    allowed(app, m)?;
    let _one = app.branding_lock.lock().await;
    if let Some(rev) = icon_revision(app).await? {
        app.st.write_in_flight(ICON, &now())?;
        let args = json!({ "path": ICON, "expected_revision": rev });
        match app.db.write("delete_note", args).await {
            Ok(_) => app.st.write_done(ICON, "deleted")?,
            Err(e) => {
                if e.definitely_not_applied() {
                    app.st.write_abandoned(ICON)?;
                }
                return Err(if e.kind() == "conflict" {
                    changing()
                } else {
                    e.into()
                });
            }
        }
        app.files.write().unwrap().remove(ICON);
    }
    changed(app, m, "icon").await
}

/// `GET /assets/sideband.webmanifest`: the web client's, with this Sideband's name and icon.
pub async fn manifest(State(app): State<Shared>) -> Response {
    let Some(dir) = &app.cfg.server.web else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let path = dir.join("assets/sideband.webmanifest");
    let mut m: Value = match tokio::fs::read(&path).await {
        Ok(b) => match serde_json::from_slice(&b) {
            Ok(v @ Value::Object(_)) => v,
            _ => {
                tracing::error!("{}: not a JSON object", path.display());
                return StatusCode::INTERNAL_SERVER_ERROR.into_response();
            }
        },
        Err(_) => return StatusCode::NOT_FOUND.into_response(),
    };
    app.branding.read().unwrap().apply_to_manifest(&mut m);
    public(
        m.to_string().into_response(),
        "application/manifest+json",
        "no-cache",
    )
}

#[derive(Deserialize)]
pub struct IconQuery {
    v: Option<String>,
}

/// `GET /assets/app-icon.png`: this Sideband's icon, when it has one of its own.
pub async fn icon(State(app): State<Shared>, Query(q): Query<IconQuery>) -> Response {
    let Some(i) = app.branding.read().unwrap().icon.clone() else {
        return StatusCode::NOT_FOUND.into_response();
    };
    let cache = if q.v.as_ref() == Some(&i.version) {
        "public, max-age=31536000, immutable"
    } else {
        "no-cache"
    };
    public(i.png.into_response(), "image/png", cache)
}

fn public(mut r: Response, ty: &'static str, cache: &'static str) -> Response {
    let h = r.headers_mut();
    h.insert(header::CONTENT_TYPE, HeaderValue::from_static(ty));
    h.insert(header::CACHE_CONTROL, HeaderValue::from_static(cache));
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    r
}

#[cfg(test)]
mod tests {
    use super::*;

    fn png(w: u32, h: u32) -> Vec<u8> {
        let mut out = vec![];
        let mut e = png::Encoder::new(&mut out, w, h);
        e.set_color(png::ColorType::Grayscale);
        let mut wr = e.write_header().unwrap();
        wr.write_image_data(&vec![7; (w * h) as usize]).unwrap();
        wr.finish().unwrap();
        out
    }

    #[test]
    fn icons_are_whole_square_pngs() {
        assert_eq!(check_icon(&png(512, 512)), Ok(512));
        for (w, h) in [(512, 511), (100, 100), (1025, 1025)] {
            assert!(check_icon(&png(w, h)).is_err(), "{w}x{h}");
        }
        let whole = png(512, 512);
        assert!(check_icon(&whole[..60]).is_err());
        assert!(check_icon(b"<svg/>").is_err());
    }

    #[test]
    fn a_name_cannot_add_markup_to_the_page() {
        let b = Branding {
            name: Some(r#"A & "B" </title><script>"#.into()),
            icon: None,
        };
        let page = r#"<meta name="apple-mobile-web-app-title" content="Sideband" /><title>Sideband</title>"#;
        let n = "A &amp; &quot;B&quot; &lt;/title&gt;&lt;script&gt;";
        assert_eq!(
            b.apply_to_page(page.into()),
            format!(
                r#"<meta name="apple-mobile-web-app-title" content="{n}" /><title>{n}</title>"#
            )
        );
    }
}

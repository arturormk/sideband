//! Map tiles for channel maps (D23), fetched by Sideband and cached on disk.
//!
//! Browsers ask Sideband (`GET /tiles/{z}/{x}/{y}.png`), never the tile server: the tile
//! server sees one identifiable client (Sideband's User-Agent, `[maps] contact`) instead of
//! every viewer, and each tile is fetched once while it is fresh, as OpenStreetMap's tile
//! usage policy asks. The page's CSP stays `img-src 'self'`.
//!
//! The cache is `[maps] cache` (by default `tiles/` beside the state file): `z/x/y.png` and
//! `z/x/y.json` (when fetched, how long it stays fresh, its `ETag` and `Last-Modified`).
//! A tile is fresh for the tile server's `max-age`, or `[maps] min_days`, whichever is
//! longer; then it is revalidated (a `304` costs the tile server nothing), and served stale
//! when the tile server can't be reached. Upstream fetches are few at a time, one per tile,
//! and limited per minute for the whole server; each participant is limited too. The oldest
//! tiles go when the cache passes `[maps] cache_mb`. It is a cache: never in the vault, and
//! deleting it loses nothing.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use axum::extract::{Path as UrlPath, State};
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use serde::{Deserialize, Serialize};
use tokio::sync::{Mutex as AsyncMutex, Semaphore};

use crate::app::{ApiError, App, Shared};
use crate::config::MapsConfig;
use crate::identity::Caller;

/// Fetches from the tile server at once.
const UPSTREAM_AT_ONCE: usize = 2;
/// How long browsers keep a tile.
const BROWSER_MAX_AGE: u64 = 24 * 3600;
/// A tile larger than this isn't one.
const TILE_MAX: usize = 1 << 20;

pub type Key = (u8, u32, u32);

pub struct Tiles {
    http: reqwest::Client,
    upstream: String,
    dir: PathBuf,
    min_age: u64,
    max_zoom: u8,
    at_once: Semaphore,
    fetching: Mutex<HashMap<Key, Arc<AsyncMutex<()>>>>,
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct Meta {
    /// Seconds since the epoch.
    fetched: u64,
    /// Seconds it stays fresh after `fetched`.
    fresh: u64,
    etag: Option<String>,
    last_modified: Option<String>,
}

/// The User-Agent Sideband fetches tiles with: the application, and where its operators can
/// be reached, when configured.
pub fn user_agent(contact: &str) -> String {
    let v = env!("CARGO_PKG_VERSION");
    if contact.is_empty() {
        format!("Sideband/{v} (channel maps; self-hosted)")
    } else {
        format!("Sideband/{v} (channel maps; +{contact})")
    }
}

fn now() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// A tile URL without its query (where a tile server's key goes) or user info.
fn redact(url: &str) -> String {
    match url::Url::parse(url) {
        Ok(mut u) => {
            u.set_query(None);
            let _ = u.set_username("");
            let _ = u.set_password(None);
            u.to_string()
        }
        Err(_) => "(the tile URL)".into(),
    }
}

/// `max-age` from `Cache-Control`, else what is left until `Expires`.
fn max_age(h: &reqwest::header::HeaderMap) -> Option<u64> {
    if let Some(cc) = h.get(header::CACHE_CONTROL).and_then(|v| v.to_str().ok()) {
        for d in cc.split(',') {
            if let Some(v) = d.trim().strip_prefix("max-age=") {
                return v.trim().parse().ok();
            }
        }
    }
    let exp = h.get(header::EXPIRES)?.to_str().ok()?;
    let t = chrono::DateTime::parse_from_rfc2822(exp).ok()?.timestamp();
    Some(t.saturating_sub(now() as i64).max(0) as u64)
}

impl Tiles {
    /// None when maps are off.
    pub fn new(m: &MapsConfig, state: &Path) -> anyhow::Result<Option<Tiles>> {
        if m.tiles.is_empty() {
            return Ok(None);
        }
        let dir = match &m.cache {
            Some(d) => d.clone(),
            None => state.parent().unwrap_or(Path::new(".")).join("tiles"),
        };
        let http = reqwest::Client::builder()
            .user_agent(user_agent(&m.contact))
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(20))
            .build()?;
        Ok(Some(Tiles {
            http,
            upstream: m.tiles.clone(),
            dir,
            min_age: u64::from(m.min_days) * 24 * 3600,
            max_zoom: m.max_zoom,
            at_once: Semaphore::new(UPSTREAM_AT_ONCE),
            fetching: Mutex::new(HashMap::new()),
        }))
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    fn paths(&self, (z, x, y): Key) -> (PathBuf, PathBuf) {
        let d = self.dir.join(z.to_string()).join(x.to_string());
        (d.join(format!("{y}.png")), d.join(format!("{y}.json")))
    }

    async fn cached(&self, k: Key) -> Option<(Vec<u8>, Meta)> {
        let (png, meta) = self.paths(k);
        let body = tokio::fs::read(&png).await.ok()?;
        let meta = tokio::fs::read(&meta)
            .await
            .ok()
            .and_then(|m| serde_json::from_slice(&m).ok())
            .unwrap_or_default();
        Some((body, meta))
    }

    async fn store(&self, k: Key, body: Option<&[u8]>, meta: &Meta) -> std::io::Result<()> {
        let (png, json) = self.paths(k);
        tokio::fs::create_dir_all(png.parent().unwrap()).await?;
        // Written aside, then renamed: a reader never sees half a tile.
        if let Some(b) = body {
            let tmp = png.with_extension("png.part");
            tokio::fs::write(&tmp, b).await?;
            tokio::fs::rename(&tmp, &png).await?;
        }
        let tmp = json.with_extension("json.part");
        tokio::fs::write(&tmp, serde_json::to_vec(meta).unwrap_or_default()).await?;
        tokio::fs::rename(&tmp, &json).await
    }

    /// A tile: from the cache while fresh; otherwise fetched (or revalidated), and stored.
    /// Stale when the tile server fails and the cache has it.
    pub async fn tile(&self, app: &App, k: Key) -> Result<Vec<u8>, ApiError> {
        if let Some((b, m)) = self.cached(k).await
            && now() < m.fetched.saturating_add(m.fresh)
        {
            return Ok(b);
        }
        // One fetch per tile: whoever comes second finds it cached.
        let lock = self.fetching.lock().unwrap().entry(k).or_default().clone();
        let _one = lock.lock().await;
        let cached = self.cached(k).await;
        if let Some((b, m)) = &cached
            && now() < m.fetched.saturating_add(m.fresh)
        {
            return Ok(b.clone());
        }
        let got = self.fetch(app, k, cached.as_ref().map(|c| &c.1)).await;
        self.fetching.lock().unwrap().remove(&k);
        match (got, cached) {
            (Ok(Some(b)), _) => Ok(b),
            (Ok(None), Some((b, _))) => Ok(b), // 304: still good
            (Ok(None), None) => Err(ApiError::new(502, "tiles", "the tile server sent nothing")),
            (Err(e), Some((b, _))) => {
                tracing::warn!("map tile {k:?}: {}; serving the cached one", e.message);
                Ok(b)
            }
            (Err(e), None) => Err(e),
        }
    }

    /// Ask the tile server, conditionally when a copy is cached. `Ok(None)`: not modified.
    async fn fetch(
        &self,
        app: &App,
        k: Key,
        had: Option<&Meta>,
    ) -> Result<Option<Vec<u8>>, ApiError> {
        let busy = |m: &str| ApiError::new(503, "tiles_busy", m.to_string());
        app.allow("*", "tile-upstream", app.cfg.maps.upstream_per_minute)
            .map_err(|_| busy("the map's tiles are coming in slowly; try again shortly"))?;
        let _slot = self
            .at_once
            .acquire()
            .await
            .map_err(|_| busy("shutting down"))?;
        let (z, x, y) = k;
        let url = self
            .upstream
            .replace("{z}", &z.to_string())
            .replace("{x}", &x.to_string())
            .replace("{y}", &y.to_string());
        let mut req = self.http.get(&url);
        if let Some(m) = had {
            if let Some(e) = &m.etag {
                req = req.header(header::IF_NONE_MATCH, e);
            }
            if let Some(l) = &m.last_modified {
                req = req.header(header::IF_MODIFIED_SINCE, l);
            }
        }
        let bad = |m: String| ApiError::new(502, "tiles", m);
        let r = req.send().await.map_err(|e| {
            // The URL may hold the tile server's key: logged without it, never sent.
            tracing::warn!("map tile {}: {}", redact(&url), e.without_url());
            bad("the tile server can't be reached".into())
        })?;
        let status = r.status();
        let fresh = max_age(r.headers()).unwrap_or(0).max(self.min_age);
        let header = |n: header::HeaderName| {
            r.headers()
                .get(n)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let mut meta = Meta {
            fetched: now(),
            fresh,
            etag: header(header::ETAG),
            last_modified: header(header::LAST_MODIFIED),
        };
        if status == StatusCode::NOT_MODIFIED {
            if let Some(m) = had {
                meta.etag = meta.etag.or_else(|| m.etag.clone());
                meta.last_modified = meta.last_modified.or_else(|| m.last_modified.clone());
            }
            if let Err(e) = self.store(k, None, &meta).await {
                tracing::warn!("map tile cache: {e}");
            }
            return Ok(None);
        }
        if !status.is_success() {
            tracing::warn!(
                "map tile {}: the tile server answered {status}",
                redact(&url)
            );
            return Err(bad(format!("the tile server answered {status}")));
        }
        let body = r.bytes().await.map_err(|e| {
            tracing::warn!("map tile {}: {}", redact(&url), e.without_url());
            bad("the tile server's answer was cut short".into())
        })?;
        if body.len() > TILE_MAX || !body.starts_with(b"\x89PNG") {
            return Err(bad(
                "the tile server sent something other than a tile".into()
            ));
        }
        if let Err(e) = self.store(k, Some(&body), &meta).await {
            tracing::warn!("map tile cache: {e}");
        }
        Ok(Some(body.to_vec()))
    }

    /// Remove the oldest tiles until the cache is under 90% of `max_bytes`.
    pub fn trim(&self, max_bytes: u64) -> std::io::Result<(usize, u64)> {
        let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
        let mut total = 0u64;
        let mut stack = vec![self.dir.clone()];
        while let Some(d) = stack.pop() {
            let Ok(rd) = std::fs::read_dir(&d) else {
                continue;
            };
            for e in rd.flatten() {
                let Ok(md) = e.metadata() else { continue };
                if md.is_dir() {
                    stack.push(e.path());
                } else if e.path().extension().is_some_and(|x| x == "png") {
                    total += md.len();
                    files.push((md.modified().unwrap_or(UNIX_EPOCH), md.len(), e.path()));
                }
            }
        }
        if total <= max_bytes {
            return Ok((0, total));
        }
        files.sort();
        let goal = max_bytes / 10 * 9;
        let mut removed = 0;
        for (_, len, p) in files {
            if total <= goal {
                break;
            }
            std::fs::remove_file(&p)?;
            let _ = std::fs::remove_file(p.with_extension("json"));
            total -= len;
            removed += 1;
        }
        Ok((removed, total))
    }
}

/// Keep the cache under `[maps] cache_mb`, hourly.
pub async fn trim_cache(app: Shared) {
    let Some(t) = app.tiles.as_ref() else {
        return;
    };
    let max = app.cfg.maps.cache_mb.saturating_mul(1 << 20);
    let mut every = tokio::time::interval(Duration::from_secs(3600));
    loop {
        every.tick().await;
        let dir = t.dir().to_path_buf();
        let app2 = app.clone();
        match tokio::task::spawn_blocking(move || app2.tiles.as_ref().unwrap().trim(max)).await {
            Ok(Ok((n, _))) if n > 0 => {
                tracing::info!("map tile cache {}: removed {n} old tiles", dir.display())
            }
            Ok(Err(e)) => tracing::warn!("map tile cache {}: {e}", dir.display()),
            _ => {}
        }
    }
}

/// `z`, `x` and `y` of a tile that exists at a zoom Sideband serves.
fn parse(z: &str, x: &str, y: &str, max_zoom: u8) -> Option<Key> {
    let digits = |s: &str| !s.is_empty() && s.len() <= 7 && s.bytes().all(|b| b.is_ascii_digit());
    let y = y.strip_suffix(".png")?;
    if !(digits(z) && digits(x) && digits(y)) {
        return None;
    }
    let z: u8 = z.parse().ok().filter(|z| *z <= max_zoom)?;
    let n = 1u32 << z;
    let (x, y): (u32, u32) = (x.parse().ok()?, y.parse().ok()?);
    (x < n && y < n).then_some((z, x, y))
}

/// `GET /tiles/{z}/{x}/{y}.png`, for signed-in participants.
pub async fn get_tile(
    State(app): State<Shared>,
    c: Caller,
    UrlPath((z, x, y)): UrlPath<(String, String, String)>,
) -> Response {
    let Some(t) = app.tiles.as_ref() else {
        return ApiError::not_found("maps are turned off").into_response();
    };
    let Some(k) = parse(&z, &x, &y, t.max_zoom) else {
        return ApiError::not_found("no such tile").into_response();
    };
    if let Err(e) = app.allow(&c.user_id, "tiles", app.cfg.limits.tiles_per_minute) {
        return e.into_response();
    }
    match t.tile(&app, k).await {
        Ok(b) => {
            let mut r = b.into_response();
            let h = r.headers_mut();
            h.insert(header::CONTENT_TYPE, HeaderValue::from_static("image/png"));
            h.insert(
                header::X_CONTENT_TYPE_OPTIONS,
                HeaderValue::from_static("nosniff"),
            );
            if let Ok(v) = HeaderValue::from_str(&format!("private, max-age={BROWSER_MAX_AGE}")) {
                h.insert(header::CACHE_CONTROL, v);
            }
            r
        }
        Err(e) => e.into_response(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tile_paths() {
        assert_eq!(parse("3", "7", "0.png", 19), Some((3, 7, 0)));
        assert_eq!(parse("0", "0", "0.png", 19), Some((0, 0, 0)));
        assert_eq!(parse("3", "8", "0.png", 19), None, "x past the edge");
        assert_eq!(parse("20", "0", "0.png", 19), None);
        assert_eq!(parse("12", "0", "0.png", 11), None, "past max_zoom");
        assert_eq!(parse("3", "1", "2", 19), None);
        assert_eq!(parse("3", "-1", "2.png", 19), None);
        assert_eq!(parse("3", "+1", "2.png", 19), None);
        assert_eq!(parse("3", "1", "..png", 19), None);
    }

    #[test]
    fn freshness_from_headers() {
        let mut h = reqwest::header::HeaderMap::new();
        assert_eq!(max_age(&h), None);
        h.insert(
            header::CACHE_CONTROL,
            "public, max-age=604800, stale-while-revalidate=1"
                .parse()
                .unwrap(),
        );
        assert_eq!(max_age(&h), Some(604800));
        let mut h = reqwest::header::HeaderMap::new();
        h.insert(
            header::EXPIRES,
            "Thu, 01 Jan 1970 00:00:00 GMT".parse().unwrap(),
        );
        assert_eq!(max_age(&h), Some(0));
    }

    #[test]
    fn keys_stay_out_of_logs() {
        assert_eq!(
            redact("https://u:p@tiles.example/3/1/2.png?key=SECRET"),
            "https://tiles.example/3/1/2.png"
        );
    }

    #[test]
    fn user_agents() {
        assert!(user_agent("").starts_with("Sideband/"));
        assert!(
            user_agent("https://maps.example/contact")
                .ends_with("(channel maps; +https://maps.example/contact)")
        );
    }
}

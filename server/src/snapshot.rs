//! A channel's map as a picture in the vault (D23): `Channels/<name>/map.png`, 600 × 600 px,
//! the stored view (`geo`) made from Sideband's cached tiles, with a marker at the centre and
//! the tile server's attribution in the corner. One small file per channel: the map can be
//! seen in Obsidian, with Sideband stopped and without a network, and the web client shows it
//! when maps are off. Tiles themselves never go into the vault (C30).
//!
//! It is made again whenever the stored view changes (here, in Obsidian, or while Sideband was
//! stopped: checked at startup), and removed with the map. Sideband's state records the view
//! it drew and the revision it wrote: an unchanged view isn't drawn twice, and a `map.png`
//! that isn't Sideband's (another revision) is never replaced or removed.

use std::io::Cursor;

use base64::Engine;
use serde_json::json;

use crate::app::{App, Event, Shared, now};
use crate::channels::Geo;
use crate::posts::channel_dir;

pub const SIZE: u32 = 600;
const TILE: i64 = 256;
const BACKGROUND: [u8; 3] = [0xe8, 0xee, 0xf2];
const MARKER: [u8; 3] = [0x0f, 0x76, 0x6e];
const INK: [u8; 3] = [0x33, 0x33, 0x33];

pub fn path_of(channel: &str) -> String {
    format!("{}/map.png", channel_dir(channel))
}

fn meta_key(channel: &str) -> String {
    format!("map-snapshot:{channel}")
}

fn geo_text(g: Geo) -> String {
    format!("{},{},{}", g.lat, g.lon, g.zoom)
}

/// The point's place on the world map at zoom `z`, in pixels (Web Mercator).
pub fn world_px(lat: f64, lon: f64, z: u8) -> (f64, f64) {
    let n = (TILE << z) as f64;
    let lat = lat.clamp(-85.051_128_78, 85.051_128_78).to_radians();
    let x = (lon + 180.0) / 360.0 * n;
    let y = (1.0 - (lat.tan() + 1.0 / lat.cos()).ln() / std::f64::consts::PI) / 2.0 * n;
    (x, y)
}

/// The tiles a view covers, and where each goes in the picture: `((x, y), (left, top))`,
/// `x` wrapped around the world; rows past the poles are left out.
pub fn tiles_for(g: Geo) -> Vec<((u32, u32), (i64, i64))> {
    let (cx, cy) = world_px(g.lat, g.lon, g.zoom);
    let half = i64::from(SIZE / 2);
    let (left, top) = (cx.round() as i64 - half, cy.round() as i64 - half);
    let n = 1i64 << g.zoom;
    let mut out = vec![];
    for ty in top.div_euclid(TILE)..=(top + i64::from(SIZE) - 1).div_euclid(TILE) {
        if ty < 0 || ty >= n {
            continue;
        }
        for tx in left.div_euclid(TILE)..=(left + i64::from(SIZE) - 1).div_euclid(TILE) {
            let wx = tx.rem_euclid(n);
            out.push(((wx as u32, ty as u32), (tx * TILE - left, ty * TILE - top)));
        }
    }
    out
}

/// A tile's pixels as RGB, 256 × 256.
fn decode(png_bytes: &[u8]) -> anyhow::Result<Vec<u8>> {
    let mut d = png::Decoder::new(Cursor::new(png_bytes));
    d.set_transformations(png::Transformations::ALPHA | png::Transformations::STRIP_16);
    let mut r = d.read_info()?;
    let mut buf = vec![0; r.output_buffer_size().unwrap_or(0)];
    let info = r.next_frame(&mut buf)?;
    let (w, h) = (info.width as usize, info.height as usize);
    let px = |i: usize| -> [u8; 3] {
        let blend = |c: u8, a: u8, bg: u8| {
            ((c as u16 * a as u16 + bg as u16 * (255 - a as u16)) / 255) as u8
        };
        match info.color_type {
            png::ColorType::Grayscale => [buf[i]; 3],
            png::ColorType::GrayscaleAlpha => {
                let (g, a) = (buf[2 * i], buf[2 * i + 1]);
                [0, 1, 2].map(|k| blend(g, a, BACKGROUND[k]))
            }
            png::ColorType::Rgb => [buf[3 * i], buf[3 * i + 1], buf[3 * i + 2]],
            png::ColorType::Rgba => {
                let a = buf[4 * i + 3];
                [0, 1, 2].map(|k| blend(buf[4 * i + k], a, BACKGROUND[k]))
            }
            png::ColorType::Indexed => BACKGROUND,
        }
    };
    // Scaled to 256 × 256 (nearest), for tile servers with other tile sizes.
    let mut out = vec![0; (TILE * TILE * 3) as usize];
    for y in 0..TILE as usize {
        for x in 0..TILE as usize {
            let p = px(y * h / TILE as usize * w + x * w / TILE as usize);
            out[(y * TILE as usize + x) * 3..][..3].copy_from_slice(&p);
        }
    }
    Ok(out)
}

/// An RGB picture being drawn.
struct Canvas {
    px: Vec<u8>,
}

impl Canvas {
    fn new() -> Canvas {
        let mut px = Vec::with_capacity((SIZE * SIZE * 3) as usize);
        for _ in 0..SIZE * SIZE {
            px.extend_from_slice(&BACKGROUND);
        }
        Canvas { px }
    }

    fn blend(&mut self, x: i64, y: i64, c: [u8; 3], alpha: f64) {
        if x < 0 || y < 0 || x >= i64::from(SIZE) || y >= i64::from(SIZE) {
            return;
        }
        let i = ((y * i64::from(SIZE) + x) * 3) as usize;
        for (k, ck) in c.iter().enumerate() {
            let v = f64::from(self.px[i + k]) * (1.0 - alpha) + f64::from(*ck) * alpha;
            self.px[i + k] = v.round() as u8;
        }
    }

    fn tile(&mut self, rgb: &[u8], left: i64, top: i64) {
        for y in 0..TILE {
            for x in 0..TILE {
                let i = ((y * TILE + x) * 3) as usize;
                self.blend(left + x, top + y, [rgb[i], rgb[i + 1], rgb[i + 2]], 1.0);
            }
        }
    }

    /// The marker: a filled circle with a white ring, edges smoothed.
    fn marker(&mut self, cx: f64, cy: f64) {
        let (r, ring) = (7.0, 2.0);
        for y in (cy - r - ring - 1.0) as i64..=(cy + r + ring + 1.0) as i64 {
            for x in (cx - r - ring - 1.0) as i64..=(cx + r + ring + 1.0) as i64 {
                let d = ((x as f64 + 0.5 - cx).powi(2) + (y as f64 + 0.5 - cy).powi(2)).sqrt();
                let cover = |edge: f64| (edge - d + 0.5).clamp(0.0, 1.0);
                self.blend(x, y, [255, 255, 255], cover(r + ring));
                self.blend(x, y, MARKER, cover(r));
            }
        }
    }

    /// The attribution, bottom right, on a light band.
    fn credit(&mut self, text: &str) {
        let text = text.replace('©', "(c)");
        let glyphs: Vec<&[&str]> = text.chars().map(glyph).collect();
        let w = (glyphs.len() as i64 * 6 - 1).min(i64::from(SIZE) - 8);
        let (x0, y0) = (i64::from(SIZE) - w - 4, i64::from(SIZE) - 8 - 4);
        for y in y0 - 2..i64::from(SIZE) {
            for x in x0 - 3..i64::from(SIZE) {
                self.blend(x, y, [255, 255, 255], 0.8);
            }
        }
        for (i, g) in glyphs.iter().enumerate() {
            for (row, bits) in g.iter().enumerate() {
                for (col, b) in bits.bytes().enumerate() {
                    if b == b'#' {
                        self.blend(x0 + i as i64 * 6 + col as i64, y0 + row as i64, INK, 1.0);
                    }
                }
            }
        }
    }

    fn png(&self, geo: Geo, credit: &str) -> anyhow::Result<Vec<u8>> {
        let mut out = vec![];
        {
            let mut e = png::Encoder::new(&mut out, SIZE, SIZE);
            e.set_color(png::ColorType::Rgb);
            e.set_depth(png::BitDepth::Eight);
            e.add_text_chunk("Software".into(), "Sideband".into())?;
            e.add_text_chunk(
                "Source".into(),
                format!("geo: [{}, {}, {}]", geo.lat, geo.lon, geo.zoom),
            )?;
            e.add_text_chunk("Copyright".into(), credit.replace('©', "(c)"))?;
            let mut w = e.write_header()?;
            w.write_image_data(&self.px)?;
            w.finish()?;
        }
        Ok(out)
    }
}

/// The picture of a view, from tiles (fetched through the cache). Fails when a tile can't be
/// had: a map with holes isn't stored.
pub async fn draw(app: &App, g: Geo) -> anyhow::Result<Vec<u8>> {
    let tiles = app
        .tiles
        .as_ref()
        .ok_or_else(|| anyhow::anyhow!("maps are off"))?;
    let mut c = Canvas::new();
    for ((x, y), (left, top)) in tiles_for(g) {
        let b = tiles
            .tile(app, (g.zoom, x, y))
            .await
            .map_err(|e| anyhow::anyhow!("tile {}/{x}/{y}: {}", g.zoom, e.message))?;
        c.tile(&decode(&b)?, left, top);
    }
    let mid = f64::from(SIZE) / 2.0;
    c.marker(mid, mid);
    c.credit(&app.cfg.maps.attribution);
    c.png(g, &app.cfg.maps.attribution)
}

/// Draws the pictures asked for (`App::redraw_map`), one at a time. Errors are logged; the
/// next change or start tries again.
pub async fn run(app: Shared) {
    let Some(mut rx) = app.snapshots.1.lock().unwrap().take() else {
        return;
    };
    while let Some(channel) = rx.recv().await {
        if let Err(e) = try_update(&app, &channel).await {
            tracing::warn!("map picture of channel {channel}: {e:#}");
        }
    }
}

async fn try_update(app: &App, channel: &str) -> anyhow::Result<()> {
    // As the channel is now: it may have changed again since it was asked for.
    let geo = match app.channels.read().unwrap().get(channel) {
        Some(c) => c.geo,
        None => return Ok(()),
    };
    if app.tiles.is_none() {
        return Ok(());
    }
    let path = path_of(channel);
    let key = meta_key(channel);
    // What Sideband last drew there: the view and the revision it wrote. A file at another
    // revision (edited or made by someone else) isn't Sideband's: it is never replaced or
    // removed.
    let drawn: Option<(String, String)> = app
        .st
        .get_meta(&key)?
        .and_then(|m| serde_json::from_str::<serde_json::Value>(&m).ok())
        .and_then(|m| {
            Some((
                m["geo"].as_str()?.to_string(),
                m["revision"].as_str()?.to_string(),
            ))
        });
    let current = app
        .db
        .read_note(&path)
        .await?
        .and_then(|n| n["revision"].as_str().map(str::to_string));
    let ours = matches!((&drawn, &current), (Some((_, r)), Some(c)) if r == c);
    if current.is_some() && !ours {
        if geo.is_some() {
            tracing::warn!(
                "{path} isn't the one Sideband drew (changed or made elsewhere); left as it is. \
                 Delete it for Sideband to draw the channel's map there."
            );
        }
        return Ok(());
    }
    match geo {
        None => {
            if let Some(rev) = current {
                app.st.write_in_flight(&path, &now())?;
                let args = json!({ "path": path, "expected_revision": rev });
                match app.db.write("delete_note", args).await {
                    Ok(_) => app.st.write_done(&path, "deleted")?,
                    Err(e) => {
                        if e.definitely_not_applied() {
                            app.st.write_abandoned(&path)?;
                        }
                        return Err(e.into());
                    }
                }
                app.files.write().unwrap().remove(&path);
                tracing::info!("map picture of channel {channel} removed");
                app.emit(Event::Channel {
                    name: channel.into(),
                });
            }
            app.st.set_meta(&key, "")?;
        }
        Some(g) => {
            if ours && drawn.as_ref().is_some_and(|(v, _)| *v == geo_text(g)) {
                return Ok(());
            }
            let png = draw(app, g).await?;
            let content = base64::engine::general_purpose::STANDARD.encode(&png);
            let (op, args) = match &current {
                Some(rev) => (
                    "replace_file",
                    json!({ "path": path, "content_base64": content, "expected_revision": rev }),
                ),
                None => (
                    "attach_file",
                    json!({ "path": path, "content_base64": content }),
                ),
            };
            let revision = match crate::scratchpad::write(app, &path, op, args).await {
                Ok(Some(r)) => r["revision"].as_str().unwrap_or_default().to_string(),
                Ok(None) => anyhow::bail!("{path} changed meanwhile; drawn again next time"),
                // The same picture: it stays at its revision.
                Err(e) if e.message.contains("differ") && current.is_some() => current.unwrap(),
                Err(e) => anyhow::bail!("{}", e.message),
            };
            let m = json!({ "geo": geo_text(g), "revision": revision });
            app.st.set_meta(&key, &m.to_string())?;
            tracing::info!("map picture of channel {channel} drawn ({})", geo_text(g));
            // Clients load the channel again, and with it the new picture.
            app.emit(Event::Channel {
                name: channel.into(),
            });
        }
    }
    Ok(())
}

/// At startup: every channel's picture as its view is now (views changed while stopped).
pub fn update_all(app: &App) {
    for name in app.channels.read().unwrap().names() {
        app.redraw_map(&name);
    }
}

/// The picture to show for a channel, when there is one: its `/files/` URL.
/// Only Sideband's picture of the view stored now, pinned to the revision it wrote (`rev`):
/// one of an earlier view, or changed elsewhere, isn't offered (the client shows the live map).
pub fn url_of(app: &App, channel: &str, geo: Option<Geo>) -> Option<String> {
    let p = path_of(channel);
    if !app.files.read().unwrap().contains(&p) {
        return None;
    }
    let m: serde_json::Value =
        serde_json::from_str(&app.st.get_meta(&meta_key(channel)).ok()??).ok()?;
    let rev = m["revision"].as_str().filter(|r| !r.is_empty())?;
    (m["geo"].as_str()? == geo_text(geo?)).then(|| format!("/files/{p}?rev={rev}"))
}

/// 5 × 8 pixel letters for the attribution (rows top to bottom, `#` drawn). Others are `?`.
fn glyph(c: char) -> &'static [&'static str] {
    match c {
        ' ' => &[],
        'A' => &[
            ".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
        'B' => &[
            "####.", "#...#", "#...#", "####.", "#...#", "#...#", "####.",
        ],
        'C' => &[
            ".###.", "#...#", "#....", "#....", "#....", "#...#", ".###.",
        ],
        'D' => &[
            "####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####.",
        ],
        'E' => &[
            "#####", "#....", "#....", "####.", "#....", "#....", "#####",
        ],
        'F' => &[
            "#####", "#....", "#....", "####.", "#....", "#....", "#....",
        ],
        'G' => &[
            ".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".####",
        ],
        'H' => &[
            "#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
        'I' => &[
            ".###.", "..#..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ],
        'J' => &[
            "..###", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##..",
        ],
        'K' => &[
            "#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#",
        ],
        'L' => &[
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ],
        'M' => &[
            "#...#", "##.##", "#.#.#", "#.#.#", "#...#", "#...#", "#...#",
        ],
        'N' => &[
            "#...#", "#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#",
        ],
        'O' => &[
            ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
        'P' => &[
            "####.", "#...#", "#...#", "####.", "#....", "#....", "#....",
        ],
        'Q' => &[
            ".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#",
        ],
        'R' => &[
            "####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#",
        ],
        'S' => &[
            ".####", "#....", "#....", ".###.", "....#", "....#", "####.",
        ],
        'T' => &[
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ],
        'U' => &[
            "#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
        'V' => &[
            "#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ],
        'W' => &[
            "#...#", "#...#", "#...#", "#.#.#", "#.#.#", "#.#.#", ".#.#.",
        ],
        'X' => &[
            "#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#",
        ],
        'Y' => &[
            "#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#..",
        ],
        'Z' => &[
            "#####", "....#", "...#.", "..#..", ".#...", "#....", "#####",
        ],
        'a' => &[
            ".....", ".....", ".###.", "....#", ".####", "#...#", ".####",
        ],
        'b' => &[
            "#....", "#....", "####.", "#...#", "#...#", "#...#", "####.",
        ],
        'c' => &[
            ".....", ".....", ".###.", "#....", "#....", "#....", ".###.",
        ],
        'd' => &[
            "....#", "....#", ".####", "#...#", "#...#", "#...#", ".####",
        ],
        'e' => &[
            ".....", ".....", ".###.", "#...#", "#####", "#....", ".###.",
        ],
        'f' => &[
            "..##.", ".#...", "####.", ".#...", ".#...", ".#...", ".#...",
        ],
        'g' => &[
            ".....", ".....", ".####", "#...#", "#...#", ".####", "....#", ".###.",
        ],
        'h' => &[
            "#....", "#....", "####.", "#...#", "#...#", "#...#", "#...#",
        ],
        'i' => &[
            "..#..", ".....", ".##..", "..#..", "..#..", "..#..", ".###.",
        ],
        'j' => &[
            "...#.", ".....", "..##.", "...#.", "...#.", "...#.", "#..#.", ".##..",
        ],
        'k' => &[
            "#....", "#....", "#..#.", "#.#..", "##...", "#.#..", "#..#.",
        ],
        'l' => &[
            ".##..", "..#..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ],
        'm' => &[
            ".....", ".....", "##.#.", "#.#.#", "#.#.#", "#.#.#", "#.#.#",
        ],
        'n' => &[
            ".....", ".....", "####.", "#...#", "#...#", "#...#", "#...#",
        ],
        'o' => &[
            ".....", ".....", ".###.", "#...#", "#...#", "#...#", ".###.",
        ],
        'p' => &[
            ".....", ".....", "####.", "#...#", "#...#", "####.", "#....", "#....",
        ],
        'q' => &[
            ".....", ".....", ".####", "#...#", "#...#", ".####", "....#", "....#",
        ],
        'r' => &[
            ".....", ".....", "#.##.", "##..#", "#....", "#....", "#....",
        ],
        's' => &[
            ".....", ".....", ".####", "#....", ".###.", "....#", "####.",
        ],
        't' => &[
            ".#...", ".#...", "####.", ".#...", ".#...", ".#..#", "..##.",
        ],
        'u' => &[
            ".....", ".....", "#...#", "#...#", "#...#", "#..##", ".##.#",
        ],
        'v' => &[
            ".....", ".....", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ],
        'w' => &[
            ".....", ".....", "#...#", "#...#", "#.#.#", "#.#.#", ".#.#.",
        ],
        'x' => &[
            ".....", ".....", "#...#", ".#.#.", "..#..", ".#.#.", "#...#",
        ],
        'y' => &[
            ".....", ".....", "#...#", "#...#", "#...#", ".####", "....#", ".###.",
        ],
        'z' => &[
            ".....", ".....", "#####", "...#.", "..#..", ".#...", "#####",
        ],
        '0' => &[
            ".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###.",
        ],
        '1' => &[
            "..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ],
        '2' => &[
            ".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####",
        ],
        '3' => &[
            "#####", "...#.", "..#..", "...#.", "....#", "#...#", ".###.",
        ],
        '4' => &[
            "...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#.",
        ],
        '5' => &[
            "#####", "#....", "####.", "....#", "....#", "#...#", ".###.",
        ],
        '6' => &[
            "..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###.",
        ],
        '7' => &[
            "#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#...",
        ],
        '8' => &[
            ".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###.",
        ],
        '9' => &[
            ".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##..",
        ],
        '.' => &[
            ".....", ".....", ".....", ".....", ".....", ".....", "..#..",
        ],
        ',' => &[
            ".....", ".....", ".....", ".....", ".....", "..#..", "..#..", ".#...",
        ],
        '-' => &[
            ".....", ".....", ".....", ".###.", ".....", ".....", ".....",
        ],
        '_' => &[
            ".....", ".....", ".....", ".....", ".....", ".....", "#####",
        ],
        ':' => &[
            ".....", "..#..", ".....", ".....", ".....", "..#..", ".....",
        ],
        '\'' => &["..#..", "..#..", "....."],
        '(' => &[
            "...#.", "..#..", ".#...", ".#...", ".#...", "..#..", "...#.",
        ],
        ')' => &[
            ".#...", "..#..", "...#.", "...#.", "...#.", "..#..", ".#...",
        ],
        '/' => &[
            "....#", "....#", "...#.", "..#..", ".#...", "#....", "#....",
        ],
        '&' => &[
            ".##..", "#..#.", "#.#..", ".#...", "#.#.#", "#..#.", ".##.#",
        ],
        _ => &[
            ".###.", "#...#", "....#", "...#.", "..#..", ".....", "..#..",
        ],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mercator() {
        let (x, y) = world_px(0.0, 0.0, 0);
        assert_eq!((x, y), (128.0, 128.0));
        let (x, _) = world_px(0.0, -180.0, 3);
        assert_eq!(x, 0.0);
        let (_, y) = world_px(85.0511287798, 0.0, 1);
        assert!(y.abs() < 1e-6);
    }

    #[test]
    fn a_view_covers_its_tiles() {
        // Madrid at 15: a 600 px square needs 3 or 4 tiles each way.
        let t = tiles_for(Geo {
            lat: 40.4168,
            lon: -3.7038,
            zoom: 15,
        });
        assert!((9..=16).contains(&t.len()), "{t:?}");
        for (_, (left, top)) in &t {
            assert!(*left > -TILE && *left < i64::from(SIZE));
            assert!(*top > -TILE && *top < i64::from(SIZE));
        }
        // At zoom 0 the one tile is all there is; nothing past the poles.
        let t = tiles_for(Geo {
            lat: 0.0,
            lon: 0.0,
            zoom: 0,
        });
        assert!(t.iter().all(|((x, y), _)| *x == 0 && *y == 0));
        // Across the antimeridian, x wraps.
        let t = tiles_for(Geo {
            lat: 0.0,
            lon: 179.99,
            zoom: 2,
        });
        assert!(t.iter().any(|((x, _), _)| *x == 0) && t.iter().any(|((x, _), _)| *x == 3));
    }

    #[test]
    fn letters_fit() {
        for c in "© OpenStreetMap contributors 0123456789 (a/b) & x, y: z.".chars() {
            for row in glyph(c) {
                assert_eq!(row.len(), 5, "{c:?}");
            }
            assert!(glyph(c).len() <= 8, "{c:?}");
        }
    }

    #[test]
    fn a_picture_is_a_png() {
        let mut c = Canvas::new();
        c.marker(300.0, 300.0);
        c.credit("© OpenStreetMap contributors");
        let g = Geo {
            lat: 1.0,
            lon: 2.0,
            zoom: 3,
        };
        let png = c.png(g, "© OpenStreetMap contributors").unwrap();
        let rgb = decode(&png).unwrap();
        assert_eq!(rgb.len(), (TILE * TILE * 3) as usize);
        assert!(png.starts_with(b"\x89PNG"));
        // The marker's middle is the marker's colour.
        let i = ((300 * SIZE + 300) * 3) as usize;
        assert_eq!(&c.px[i..i + 3], &MARKER);
    }
}

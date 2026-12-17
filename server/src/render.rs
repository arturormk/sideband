//! Untrusted Markdown → HTML that is safe to insert into Sideband's page (D12, spike 4).
//!
//! Two stages, both on the server:
//! 1. `pulldown-cmark` parses CommonMark + GFM + Obsidian wikilinks. Links and images
//!    are rewritten in the event stream: vault references become Sideband routes
//!    (`/vault/<path>` for notes, `/files/<path>` for bytes) only when they resolve to a
//!    vault file; remote images become links (nothing loads from elsewhere: no tracking
//!    pixels); task markers become text.
//! 2. `ammonia` (html5ever, an allowlist) cleans the result, raw HTML in the Markdown
//!    included: http, https and mailto only; relative URLs only to `/files/`, `/vault/` or
//!    `#`; images and media only from `/files/`; no `id`, `name`, `style` or event
//!    attributes; `rel="noopener noreferrer nofollow"` on links; classes from a list.
//!
//! The browser inserts the result with `innerHTML`, under a CSP that would still stop
//! scripts if this let one through.

use std::borrow::Cow;
use std::collections::{BTreeSet, HashMap};

use pulldown_cmark::{CowStr, Event, LinkType, Options, Parser, Tag, TagEnd};

/// The vault's files, for resolving references (kept current from `changes`).
#[derive(Default)]
pub struct Vault {
    paths: BTreeSet<String>,
    /// Lowercased file name → paths with that name.
    by_name: HashMap<String, Vec<String>>,
}

impl Vault {
    pub fn new(paths: impl IntoIterator<Item = String>) -> Self {
        let mut v = Vault::default();
        for p in paths {
            v.insert(p);
        }
        v
    }

    pub fn insert(&mut self, path: String) {
        if !crate::names::safe_vault_path(&path) || self.paths.contains(&path) {
            return;
        }
        let name = path.rsplit('/').next().unwrap_or(&path).to_lowercase();
        self.by_name.entry(name).or_default().push(path.clone());
        self.paths.insert(path);
    }

    pub fn remove(&mut self, path: &str) {
        if self.paths.remove(path) {
            let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
            if let Some(v) = self.by_name.get_mut(&name) {
                v.retain(|p| p != path);
            }
        }
    }

    pub fn contains(&self, path: &str) -> bool {
        self.paths.contains(path)
    }

    pub fn len(&self) -> usize {
        self.paths.len()
    }

    pub fn is_empty(&self) -> bool {
        self.paths.is_empty()
    }

    /// Obsidian-like, case-insensitive: the exact path (or with `.md`); a name alone by
    /// name anywhere; `Folder/Name` by path suffix. The shortest path wins. Hidden files
    /// are never in the index, so never resolved.
    pub fn resolve(&self, target: &str) -> Option<&str> {
        let t = target.trim().trim_start_matches('/');
        if t.is_empty() {
            return None;
        }
        let lower = t.to_lowercase();
        let wants = [lower.clone(), format!("{lower}.md")];
        if !t.contains('/') {
            for w in &wants {
                if let Some(v) = self.by_name.get(w)
                    && let Some(p) = shortest(v.iter())
                {
                    return Some(p);
                }
            }
            return None;
        }
        let name = lower.rsplit('/').next().unwrap_or(&lower).to_string();
        for (w, n) in wants.iter().zip([name.clone(), format!("{name}.md")]) {
            let suffix = format!("/{w}");
            let hits: Vec<&String> = self
                .by_name
                .get(&n)
                .map(|v| {
                    v.iter()
                        .filter(|p| {
                            let l = p.to_lowercase();
                            l == *w || l.ends_with(&suffix)
                        })
                        .collect()
                })
                .unwrap_or_default();
            if let Some(p) = shortest(hits.into_iter()) {
                return Some(p);
            }
        }
        None
    }
}

fn shortest<'a>(cands: impl Iterator<Item = &'a String>) -> Option<&'a str> {
    cands.min_by_key(|p| p.len()).map(|p| p.as_str())
}

#[derive(PartialEq)]
enum Kind {
    Image,
    Svg,
    Video,
    Audio,
    Other,
}

fn kind(path: &str) -> Kind {
    let ext = path
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" | "jpg" | "jpeg" | "gif" | "webp" => Kind::Image,
        "svg" => Kind::Svg,
        "mp4" | "m4v" | "webm" | "mov" => Kind::Video,
        "mp3" | "m4a" | "ogg" | "oga" | "opus" | "wav" | "flac" => Kind::Audio,
        _ => Kind::Other,
    }
}

/// Percent-encode each segment of a vault path for a URL.
pub fn encode_path(path: &str) -> String {
    let mut out = String::with_capacity(path.len());
    for (i, seg) in path.split('/').enumerate() {
        if i > 0 {
            out.push('/');
        }
        for b in seg.bytes() {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                out.push(b as char);
            } else {
                out.push_str(&format!("%{b:02X}"));
            }
        }
    }
    out
}

fn percent_decode(s: &str) -> Option<String> {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%' {
            let h = std::str::from_utf8(b.get(i + 1..i + 3)?).ok()?;
            out.push(u8::from_str_radix(h, 16).ok()?);
            i += 3;
        } else {
            out.push(b[i]);
            i += 1;
        }
    }
    String::from_utf8(out).ok()
}

/// Does a link destination name a scheme (`x:` before any `/`, `?` or `#`)?
fn has_scheme(dest: &str) -> bool {
    match dest.find([':', '/', '?', '#']) {
        Some(i) => dest.as_bytes()[i] == b':' && i > 0,
        None => false,
    }
}

/// A relative Markdown path, from the note's folder, kept inside the vault.
fn join(base_dir: &str, rel: &str) -> Option<String> {
    let rel = percent_decode(rel.split(['?', '#']).next().unwrap_or(""))?;
    let mut parts: Vec<&str> = if rel.starts_with('/') {
        vec![]
    } else {
        base_dir.split('/').filter(|s| !s.is_empty()).collect()
    };
    for seg in rel.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop()?;
            }
            s => parts.push(s),
        }
    }
    Some(parts.join("/"))
}

fn attr(s: &str) -> String {
    let mut out = String::new();
    pulldown_cmark_escape::escape_html(&mut out, s).ok();
    out
}

/// What a `Start` became, so its `End` can follow.
enum Opened {
    Same,
    /// An image shown as a link: close the link.
    ImageAsLink,
    /// Emit this HTML at the end.
    Html(&'static str),
    /// Swallow events up to the matching end (media embeds carry no text).
    Skip,
}

/// Markdown → HTML, links resolved, not yet sanitised.
pub fn to_html(md: &str, note_dir: &str, vault: &Vault) -> String {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_WIKILINKS
        | Options::ENABLE_GFM;
    let mut out: Vec<Event> = Vec::new();
    let mut stack: Vec<Opened> = Vec::new();
    let mut skip = 0usize;

    for ev in Parser::new_ext(md, opts) {
        if skip > 0 {
            match ev {
                Event::Start(_) => skip += 1,
                Event::End(_) => {
                    skip -= 1;
                    if skip == 0 {
                        stack.pop();
                    }
                }
                _ => {}
            }
            continue;
        }
        match ev {
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let wiki = matches!(link_type, LinkType::WikiLink { .. });
                let local = wiki || !(has_scheme(&dest_url) || dest_url.starts_with('#'));
                if !local || dest_url.starts_with("//") {
                    // A scheme (ammonia judges it), a fragment, or `//host` (ammonia drops it).
                    out.push(Event::Start(Tag::Link {
                        link_type,
                        dest_url,
                        title,
                        id,
                    }));
                    stack.push(Opened::Same);
                    continue;
                }
                let target = if wiki {
                    dest_url.split('#').next().map(str::to_string)
                } else {
                    join(note_dir, &dest_url)
                };
                match target.as_deref().and_then(|t| vault.resolve(t)) {
                    Some(p) => {
                        let route = if p.ends_with(".md") { "vault" } else { "files" };
                        out.push(Event::Start(Tag::Link {
                            link_type: LinkType::Inline,
                            dest_url: CowStr::from(format!("/{route}/{}", encode_path(p))),
                            title,
                            id,
                        }));
                        stack.push(Opened::Same);
                    }
                    None => {
                        out.push(Event::InlineHtml(r#"<span class="unresolved">"#.into()));
                        stack.push(Opened::Html("</span>"));
                    }
                }
            }
            Event::Start(Tag::Image {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let wiki = matches!(link_type, LinkType::WikiLink { .. });
                if !wiki && has_scheme(&dest_url) {
                    let lower = dest_url.to_ascii_lowercase();
                    if lower.starts_with("http://") || lower.starts_with("https://") {
                        // Remote images are not loaded: shown as a link to them.
                        out.push(Event::InlineHtml(r#"<span class="external-image">"#.into()));
                        out.push(Event::Start(Tag::Link {
                            link_type: LinkType::Inline,
                            dest_url,
                            title,
                            id,
                        }));
                        stack.push(Opened::ImageAsLink);
                    } else {
                        out.push(Event::InlineHtml(r#"<span class="unresolved">"#.into()));
                        stack.push(Opened::Html("</span>"));
                    }
                    continue;
                }
                let target = if wiki {
                    Some(dest_url.to_string())
                } else if dest_url.starts_with("//") {
                    None
                } else {
                    join(note_dir, &dest_url)
                };
                let Some(p) = target.as_deref().and_then(|t| vault.resolve(t)) else {
                    out.push(Event::InlineHtml(r#"<span class="unresolved">"#.into()));
                    stack.push(Opened::Html("</span>"));
                    continue;
                };
                let url = format!("/files/{}", encode_path(p));
                match kind(p) {
                    Kind::Image | Kind::Svg => {
                        let src = if kind(p) == Kind::Image {
                            format!("{url}?size=1024")
                        } else {
                            url
                        };
                        out.push(Event::Start(Tag::Image {
                            link_type: LinkType::Inline,
                            dest_url: src.into(),
                            title,
                            id,
                        }));
                        stack.push(Opened::Same);
                    }
                    Kind::Video | Kind::Audio => {
                        let tag = if kind(p) == Kind::Video {
                            "video"
                        } else {
                            "audio"
                        };
                        out.push(Event::Html(
                            format!(
                                r#"<{tag} class="embed" controls preload="metadata" src="{}"></{tag}>"#,
                                attr(&url)
                            )
                            .into(),
                        ));
                        stack.push(Opened::Skip);
                        skip = 1;
                    }
                    Kind::Other => {
                        let name = p.rsplit('/').next().unwrap_or(p);
                        out.push(Event::Html(
                            format!(
                                r#"<a class="embed" href="{}">{}</a>"#,
                                attr(&url),
                                attr(name)
                            )
                            .into(),
                        ));
                        stack.push(Opened::Skip);
                        skip = 1;
                    }
                }
            }
            Event::End(end @ (TagEnd::Link | TagEnd::Image)) => match stack.pop() {
                Some(Opened::Same) | None => out.push(Event::End(end)),
                Some(Opened::ImageAsLink) => {
                    out.push(Event::End(TagEnd::Link));
                    out.push(Event::InlineHtml("</span>".into()));
                }
                Some(Opened::Html(h)) => out.push(Event::InlineHtml(h.into())),
                Some(Opened::Skip) => {}
            },
            Event::TaskListMarker(done) => out.push(Event::InlineHtml(
                if done {
                    r#"<span class="task done">☑</span> "#
                } else {
                    r#"<span class="task">☐</span> "#
                }
                .into(),
            )),
            e => out.push(e),
        }
    }
    let mut html = String::new();
    pulldown_cmark::html::push_html(&mut html, out.into_iter());
    html
}

const CLASSES: &[&str] = &[
    "unresolved",
    "external-image",
    "embed",
    "task",
    "done",
    "footnote-reference",
    "footnote-definition",
    "footnote-definition-label",
    "markdown-alert-note",
    "markdown-alert-tip",
    "markdown-alert-important",
    "markdown-alert-warning",
    "markdown-alert-caution",
];

fn allowed_class(c: &str) -> bool {
    CLASSES.contains(&c)
        || c.strip_prefix("language-").is_some_and(|l| {
            !l.is_empty()
                && l.len() <= 32
                && l.bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-_+#".contains(&b))
        })
}

fn local_url(u: &str) -> Option<Cow<'_, str>> {
    let ok = (u.starts_with("/files/") || u.starts_with("/vault/") || u.starts_with('#'))
        && !u.contains('\\');
    ok.then_some(Cow::Borrowed(u))
}

fn filter<'u>(element: &str, attribute: &str, value: &'u str) -> Option<Cow<'u, str>> {
    match (element, attribute) {
        (_, "class") => {
            let kept: Vec<&str> = value
                .split_whitespace()
                .filter(|c| allowed_class(c))
                .collect();
            (!kept.is_empty()).then(|| Cow::Owned(kept.join(" ")))
        }
        ("img" | "video" | "audio", "src") => {
            value.starts_with("/files/").then_some(Cow::Borrowed(value))
        }
        (_, "width" | "height") => (value.len() <= 4 && value.bytes().all(|b| b.is_ascii_digit()))
            .then_some(Cow::Borrowed(value)),
        _ => Some(Cow::Borrowed(value)),
    }
}

pub fn cleaner() -> ammonia::Builder<'static> {
    let mut b = ammonia::Builder::default();
    b.url_schemes(["http", "https", "mailto"].into())
        .link_rel(Some("noopener noreferrer nofollow"))
        .url_relative(ammonia::UrlRelative::Custom(Box::new(local_url)))
        .add_tags(["video", "audio"])
        .add_tag_attributes("video", ["src", "controls", "preload"])
        .add_tag_attributes("audio", ["src", "controls", "preload"])
        .rm_tags(["area", "map"])
        .attribute_filter(filter);
    for t in [
        "a",
        "span",
        "code",
        "div",
        "sup",
        "video",
        "audio",
        "blockquote",
        "p",
    ] {
        b.add_tag_attributes(t, ["class"]);
    }
    b
}

/// The whole pipeline: what the server sends to the browser.
pub fn render(md: &str, note_dir: &str, vault: &Vault, clean: &ammonia::Builder) -> String {
    clean.clean(&to_html(md, note_dir, vault)).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn vault() -> Vault {
        Vault::new([
            "Channels/lab/Posts/2026-12/note.md".to_string(),
            "Channels/lab/Documents/01LAB/photo.png".into(),
            "Channels/lab/Documents/01LAB/clip.mp4".into(),
            "Channels/lab/Documents/01LAB/My File.pdf".into(),
            "Other/note.md".into(),
            ".vaultdb/server.token".into(),
        ])
    }

    #[test]
    fn resolution() {
        let v = vault();
        assert_eq!(v.resolve("note"), Some("Other/note.md"));
        assert_eq!(
            v.resolve("2026-12/NOTE"),
            Some("Channels/lab/Posts/2026-12/note.md")
        );
        assert_eq!(
            v.resolve("my file.pdf"),
            Some("Channels/lab/Documents/01LAB/My File.pdf")
        );
        assert_eq!(v.resolve(".vaultdb/server.token"), None);
        assert_eq!(v.resolve("server.token"), None);
    }

    fn r(md: &str) -> String {
        render(md, "Channels/lab/Posts/2026-12", &vault(), &cleaner())
    }

    #[test]
    fn wikilinks_resolve_to_routes() {
        assert!(
            r("[[2026-12/note]]").contains(r#"href="/vault/Channels/lab/Posts/2026-12/note.md""#)
        );
        assert!(
            r("![[photo.png]]")
                .contains(r#"src="/files/Channels/lab/Documents/01LAB/photo.png?size=1024""#)
        );
        assert!(r("![[clip.mp4]]").contains("<video"));
        assert!(r("![[My File.pdf]]").contains("My%20File.pdf"));
        assert!(r("[[missing]]").contains(r#"class="unresolved""#));
    }

    #[test]
    fn relative_links_stay_in_the_vault() {
        assert!(r("[n](note.md)").contains("/vault/Channels/lab/Posts/2026-12/note.md"));
        assert!(!r("[t](../../../../../.vaultdb/server.token)").contains("href"));
        assert!(!r("[t](//evil.example/x)").contains("href"));
    }

    #[test]
    fn remote_images_become_links() {
        let h = r("![pixel](https://evil.example/p.png)");
        assert!(!h.contains("<img"), "{h}");
        assert!(h.contains(r#"href="https://evil.example/p.png""#), "{h}");
    }

    #[test]
    fn scripts_and_handlers_go() {
        let h =
            r(r#"<img src=x onerror=alert(1)><script>alert(1)</script>[x](javascript:alert(1))"#);
        assert!(
            !h.contains("onerror") && !h.contains("<script") && !h.contains("javascript"),
            "{h}"
        );
    }
}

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
    /// Lowercased path → paths (that differ only in case).
    by_path: HashMap<String, Vec<String>>,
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
        self.by_path
            .entry(path.to_lowercase())
            .or_default()
            .push(path.clone());
        self.paths.insert(path);
    }

    pub fn remove(&mut self, path: &str) {
        if self.paths.remove(path) {
            let name = path.rsplit('/').next().unwrap_or(path).to_lowercase();
            if let Some(v) = self.by_name.get_mut(&name) {
                v.retain(|p| p != path);
            }
            if let Some(v) = self.by_path.get_mut(&path.to_lowercase()) {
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

    /// The file at this vault path (or with `.md`), case ignored.
    fn exact(&self, path: &str) -> Option<&str> {
        let l = path.to_lowercase();
        [self.by_path.get(&l), self.by_path.get(&format!("{l}.md"))]
            .into_iter()
            .flatten()
            .find_map(|v| shortest(v.iter()))
    }

    /// A wikilink's target from a note in `dir`, as Obsidian and VaultDB (its D40)
    /// resolve it, case ignored: `./Name` and `../Folder/Name` relative to the note's
    /// folder; otherwise the vault path itself (for a bare name, a file at the root),
    /// then a bare name beside the note, then the name anywhere, or `Folder/Name` as a
    /// path suffix. Where VaultDB calls several matches ambiguous, the shortest path is
    /// taken. Hidden files are never in the index, so never resolved.
    pub fn resolve(&self, dir: &str, target: &str) -> Option<&str> {
        let t = target.trim();
        if is_relative(t) {
            return normalize(&format!("{dir}/{t}")).and_then(|n| self.exact(&n));
        }
        let t = t.trim_start_matches('/');
        if t.is_empty() {
            return None;
        }
        if let Some(p) = self.exact(t) {
            return Some(p);
        }
        if !t.contains('/')
            && !dir.is_empty()
            && let Some(p) = self.exact(&format!("{dir}/{t}"))
        {
            return Some(p);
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
                        .filter(|p| p.to_lowercase().ends_with(&suffix))
                        .collect()
                })
                .unwrap_or_default();
            if let Some(p) = shortest(hits.into_iter()) {
                return Some(p);
            }
        }
        None
    }

    /// A Markdown link's destination from a note in `dir`: relative to the note's folder
    /// (or the vault root with a leading `/`); failing that, one without a `/` as a
    /// wikilink would find it, as VaultDB does.
    pub fn resolve_markdown(&self, dir: &str, dest: &str) -> Option<&str> {
        let rel = percent_decode(dest.split(['?', '#']).next().unwrap_or(""))?;
        if let Some(p) = join(dir, &rel).and_then(|j| self.exact(&j)) {
            return Some(p);
        }
        if rel.contains('/') {
            None
        } else {
            self.resolve(dir, &rel)
        }
    }
}

/// A wikilink written relative to the note's folder: `./Name`, `../Name`.
fn is_relative(target: &str) -> bool {
    target.starts_with("./") || target.starts_with("../")
}

/// `a/./b/../c` → `a/c`; None if it climbs out of the vault.
fn normalize(path: &str) -> Option<String> {
    let mut parts: Vec<&str> = Vec::new();
    for seg in path.split('/') {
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

/// Where a relative wikilink that resolves nowhere would put its note, for a link that
/// offers to create it: inside the vault, a safe path, `.md` added unless written.
fn missing_note(dir: &str, target: &str) -> Option<String> {
    let mut p = normalize(&format!("{dir}/{}", target.trim()))?;
    if !p.to_lowercase().ends_with(".md") {
        p.push_str(".md");
    }
    crate::names::safe_vault_path(&p).then_some(p)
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

/// A relative Markdown path (decoded), from the note's folder, kept inside the vault.
fn join(base_dir: &str, rel: &str) -> Option<String> {
    if rel.starts_with('/') {
        normalize(rel)
    } else {
        normalize(&format!("{base_dir}/{rel}"))
    }
}

/// A wikilink's target without the `\` that escapes its `|` in a table's row
/// (`[[Name\|text]]`): the parser leaves it on the target.
fn unescape_pothole<'a>(link_type: &LinkType, dest: CowStr<'a>) -> CowStr<'a> {
    match (link_type, dest.strip_suffix('\\')) {
        (LinkType::WikiLink { has_pothole: true }, Some(d)) => CowStr::from(d.to_string()),
        _ => dest,
    }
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
    // A `[[./Name]]` without display text shows `Name`.
    let mut strip_dot = false;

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
        if strip_dot {
            strip_dot = false;
            if let Event::Text(t) = &ev
                && let Some(rest) = t.strip_prefix("./")
            {
                out.push(Event::Text(CowStr::from(rest.to_string())));
                continue;
            }
        }
        match ev {
            Event::Start(Tag::Link {
                link_type,
                dest_url,
                title,
                id,
            }) => {
                let dest_url = unescape_pothole(&link_type, dest_url);
                let wiki = matches!(link_type, LinkType::WikiLink { .. });
                strip_dot = matches!(link_type, LinkType::WikiLink { has_pothole: false })
                    && dest_url.starts_with("./");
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
                let wiki_target = dest_url.split('#').next().unwrap_or("");
                let found = if wiki {
                    vault.resolve(note_dir, wiki_target)
                } else {
                    vault.resolve_markdown(note_dir, &dest_url)
                };
                let missing = match found {
                    None if wiki && is_relative(wiki_target.trim()) => {
                        missing_note(note_dir, wiki_target)
                    }
                    _ => None,
                };
                if let Some(m) = missing {
                    out.push(Event::InlineHtml(
                        format!(r#"<a class="missing" href="/vault/{}">"#, encode_path(&m)).into(),
                    ));
                    stack.push(Opened::Html("</a>"));
                    continue;
                }
                match found {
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
                let dest_url = unescape_pothole(&link_type, dest_url);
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
                let found = if wiki {
                    vault.resolve(note_dir, &dest_url)
                } else if dest_url.starts_with("//") {
                    None
                } else {
                    vault.resolve_markdown(note_dir, &dest_url)
                };
                let Some(p) = found else {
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
    "missing",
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

    /// In a table's row a wikilink's `|` is escaped, as Obsidian writes it.
    #[test]
    fn wikilinks_in_tables() {
        let v = Vault::new(["Attachments/a/pic.png".to_string()]);
        let md = "| a | b |\n|---|---|\n| [[Attachments/a/pic.png\\|the pic]] | ![[Attachments/a/pic.png\\|alt]] |\n";
        let h = to_html(md, "Channels/c/Wiki", &v);
        assert!(
            h.contains(r#"<a href="/files/Attachments/a/pic.png">the pic</a>"#),
            "{h}"
        );
        assert!(
            h.contains(r#"<img src="/files/Attachments/a/pic.png?size=1024" alt="alt""#),
            "{h}"
        );
    }

    #[test]
    fn resolution() {
        let v = vault();
        assert_eq!(v.resolve("", "note"), Some("Other/note.md"));
        assert_eq!(
            v.resolve("", "2026-12/NOTE"),
            Some("Channels/lab/Posts/2026-12/note.md")
        );
        assert_eq!(
            v.resolve("", "my file.pdf"),
            Some("Channels/lab/Documents/01LAB/My File.pdf")
        );
        assert_eq!(v.resolve("", ".vaultdb/server.token"), None);
        assert_eq!(v.resolve("", "server.token"), None);
        assert_eq!(
            v.resolve("Channels/lab", "./../../.vaultdb/server.token"),
            None
        );
    }

    /// The rules VaultDB D40 follows, as checked in Obsidian: the root first, then the
    /// note's own folder, then anywhere; `./` and `../` relative to the note.
    #[test]
    fn resolution_as_obsidian() {
        let with_root = Vault::new(
            [
                "Home.md",
                "Channels/a/Wiki/Home.md",
                "Channels/a/Wiki/Other.md",
                "Channels/b/Wiki/Home.md",
                "Channels/b/Wiki/Other.md",
                "Channels/b/Wiki/Only b.md",
            ]
            .map(String::from),
        );
        let a = "Channels/a/Wiki";
        let b = "Channels/b/Wiki";
        assert_eq!(with_root.resolve(a, "Home"), Some("Home.md"));
        assert_eq!(
            with_root.resolve(a, "./Home"),
            Some("Channels/a/Wiki/Home.md")
        );
        assert_eq!(
            with_root.resolve(b, "./home"),
            Some("Channels/b/Wiki/Home.md")
        );
        assert_eq!(
            with_root.resolve(b, "./Home.md"),
            Some("Channels/b/Wiki/Home.md")
        );
        assert_eq!(
            with_root.resolve(a, "Other"),
            Some("Channels/a/Wiki/Other.md")
        );
        assert_eq!(
            with_root.resolve(b, "Other"),
            Some("Channels/b/Wiki/Other.md")
        );
        assert_eq!(
            with_root.resolve(a, "Only b"),
            Some("Channels/b/Wiki/Only b.md")
        );
        assert_eq!(with_root.resolve(a, "./Only b"), None);
        assert_eq!(
            with_root.resolve(a, "../../b/Wiki/Other"),
            Some("Channels/b/Wiki/Other.md")
        );
        assert_eq!(with_root.resolve(a, "../../../../Home"), None);
        assert_eq!(
            with_root.resolve(a, "Channels/b/Wiki/Home"),
            Some("Channels/b/Wiki/Home.md")
        );
        assert_eq!(
            with_root.resolve(a, "b/Wiki/Home"),
            Some("Channels/b/Wiki/Home.md")
        );
        // Markdown links: relative to the note, else a bare name as a wikilink would.
        assert_eq!(
            with_root.resolve_markdown(a, "Only%20b.md"),
            Some("Channels/b/Wiki/Only b.md")
        );
        assert_eq!(
            with_root.resolve_markdown(a, "Other.md"),
            Some("Channels/a/Wiki/Other.md")
        );
        assert_eq!(with_root.resolve_markdown(a, "/Home.md"), Some("Home.md"));
        assert_eq!(with_root.resolve_markdown(a, "x/Other.md"), None);
    }

    #[test]
    fn wiki_links_between_pages() {
        let v = Vault::new(["Home.md", "Channels/a/Wiki/Home.md"].map(String::from));
        let r = |md| render(md, "Channels/a/Wiki", &v, &cleaner());
        let h = r("[[./Home]] [[./Home|start]] [[Home]]");
        assert!(
            h.contains(r#"<a href="/vault/Channels/a/Wiki/Home.md" rel="noopener noreferrer nofollow">Home</a>"#),
            "{h}"
        );
        assert!(h.contains(">start</a>"), "{h}");
        assert!(h.contains(r#"<a href="/vault/Home.md""#), "{h}");
        assert!(!h.contains("./Home"), "{h}");
        // A page not written yet: a link to where it would be, to offer creating it.
        let h = r("[[./Opening hours]] [[./Opening hours|when]]");
        assert!(
            h.contains(r#"<a class="missing" href="/vault/Channels/a/Wiki/Opening%20hours.md" rel="noopener noreferrer nofollow">Opening hours</a>"#),
            "{h}"
        );
        assert!(h.contains(">when</a>"), "{h}");
        // Not out of the vault, nor to a hidden file.
        assert!(!r("[[../../../../x]]").contains("href"));
        assert!(!r("[[./.hidden]]").contains("href"));
        // A bare name that resolves nowhere stays unresolved, with no link.
        assert!(r("[[Nowhere]]").contains(r#"<span class="unresolved">Nowhere</span>"#));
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

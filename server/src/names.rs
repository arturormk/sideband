//! Names that become parts of vault paths, checked for their form (PLAN.md §2.3).
//! This is about paths and links, not trust.

use anyhow::bail;

/// Names Windows can't use as files: vaults may be synced there (C32).
const RESERVED: &[&str] = &[
    "con", "prn", "aux", "nul", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// A handle: chosen once, names files (`Participants/<handle>.md`, scratchpads, post files)
/// and is used for mentions. 2–32 of `a-z 0-9 - _`, starting with a letter.
pub fn check_handle(h: &str) -> anyhow::Result<()> {
    let ok = (2..=32).contains(&h.len())
        && h.starts_with(|c: char| c.is_ascii_lowercase())
        && h.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        && !RESERVED.contains(&h);
    if !ok {
        bail!("a handle is 2 to 32 lowercase letters, digits, '-' or '_', starting with a letter");
    }
    Ok(())
}

/// A channel name: a folder under `Channels/`. 1–64 of `a-z 0-9 - _`, starting with a
/// letter or digit.
pub fn check_channel(c: &str) -> anyhow::Result<()> {
    let ok = (1..=64).contains(&c.len())
        && c.starts_with(|c: char| c.is_ascii_lowercase() || c.is_ascii_digit())
        && c.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-' || b == b'_')
        && !RESERVED.contains(&c);
    if !ok {
        bail!("invalid channel name {c:?}: lowercase letters, digits, '-' and '_'");
    }
    Ok(())
}

/// A file name from a client, made safe to be the last part of a path that Sideband
/// chooses: letters, digits, `.`, `-` and `_` kept (non-ASCII letters too), anything else
/// becomes `-`; no leading dot; at most 100 bytes; an extension is required (VaultDB
/// refuses files without one).
pub fn file_name(raw: &str) -> anyhow::Result<String> {
    let raw = raw.rsplit(['/', '\\']).next().unwrap_or("");
    let mut out = String::new();
    for c in raw.chars() {
        let keep = c.is_alphanumeric() || matches!(c, '.' | '-' | '_');
        let c = if keep { c } else { '-' };
        if c == '-' && out.ends_with('-') {
            continue;
        }
        out.push(c);
    }
    while out.contains("..") {
        out = out.replace("..", ".");
    }
    let mut out = out.trim_matches(|c| c == '.' || c == '-').to_string();
    if out.len() > 100 {
        let (stem, ext) = out.rsplit_once('.').unwrap_or((&out, ""));
        let ext = &ext[..ext.len().min(16)];
        let mut stem = stem.to_string();
        while stem.len() + ext.len() + 1 > 100 {
            stem.pop();
        }
        out = format!("{stem}.{ext}");
    }
    let Some((stem, ext)) = out.rsplit_once('.') else {
        bail!("file name {raw:?} needs an extension, like photo.jpg");
    };
    if stem.is_empty() || ext.is_empty() || !ext.chars().all(|c| c.is_ascii_alphanumeric()) {
        bail!("file name {raw:?} needs an extension, like photo.jpg");
    }
    if RESERVED.contains(&stem.to_ascii_lowercase().as_str()) {
        bail!("file name {raw:?} is reserved");
    }
    Ok(out)
}

/// What a tag may be, as [`check_tag`] tells a participant whose tag it refuses.
pub const TAG_RULE: &str = "a tag is 1 to 40 letters, digits, '-', '_' or '/' \
     (no dots or spaces), not only digits, and doesn't start with '/'";

/// A tag, valid in Obsidian too (C29): 1–40 bytes of letters, digits, `-`, `_`, `/`, not
/// only digits (Obsidian doesn't take `#1984` for a tag), not starting with `/`.
pub fn check_tag(t: &str) -> anyhow::Result<()> {
    let ok = (1..=40).contains(&t.len())
        && t.chars()
            .all(|c| c.is_alphanumeric() || matches!(c, '-' | '_' | '/'))
        && !t.chars().all(|c| c.is_numeric())
        && !t.starts_with('/');
    if !ok {
        bail!("invalid tag {t:?}: {TAG_RULE}");
    }
    Ok(())
}

/// Whether two tags are the same tag. Tags keep the case they are written in (`#camelCase`),
/// but, as in Obsidian, `#tag` and `#TAG` are one tag.
pub fn same_tag(a: &str, b: &str) -> bool {
    a == b || a.to_lowercase() == b.to_lowercase()
}

/// A scratchpad entry's heading: one line of 1–120 characters, not itself a heading marker.
pub fn check_heading(h: &str) -> anyhow::Result<()> {
    let ok = !h.trim().is_empty()
        && h.chars().count() <= 120
        && h == h.trim()
        && !h.contains(['\n', '\r'])
        && !h.starts_with('#');
    if !ok {
        bail!("an entry heading is one line of 1 to 120 characters, without a leading '#'");
    }
    Ok(())
}

/// A wiki page's name (D26), which is its file's name: 1–100 characters; none of
/// `[ ] # ^ | \ / :`, which Obsidian refuses in names, nor `* " < > ?` and control
/// characters, which Windows refuses (vaults are synced there); no leading dot, no space at
/// either end, no trailing dot.
pub fn check_page(name: &str) -> anyhow::Result<()> {
    let n = name.chars().count();
    let ok = (1..=100).contains(&n)
        && !name.chars().any(|c| {
            c.is_control()
                || matches!(
                    c,
                    '[' | ']' | '#' | '^' | '|' | '\\' | '/' | ':' | '*' | '"' | '<' | '>' | '?'
                )
        })
        && !name.starts_with('.')
        && !name.ends_with('.')
        && name == name.trim();
    if !ok {
        bail!(
            "a page name is 1 to 100 characters, without [ ] # ^ | \\ / : * \" < > ? or a \
             leading dot, a trailing dot or spaces at either end"
        );
    }
    Ok(())
}

/// A vault path a browser may ask for: no hidden or empty segments, no `..`.
pub fn safe_vault_path(p: &str) -> bool {
    !p.is_empty()
        && p.len() <= 1024
        && p.split('/')
            .all(|s| !s.is_empty() && !s.starts_with('.') && !s.contains(['\\', '\0', '\r', '\n']))
}

/// Is `id` a ULID (post and draft ids)?
pub fn is_ulid(id: &str) -> bool {
    id.len() == 26 && ulid::Ulid::from_string(id).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags() {
        for ok in [
            "idea",
            "camelCase",
            "y1984",
            "inbox/to-read",
            "snake_case",
            "ñandú",
            "v1-0",
            "-1",
        ] {
            assert!(check_tag(ok).is_ok(), "{ok}");
        }
        for bad in [
            "",
            "v1.0",
            "two words",
            "1984",
            "/inbox",
            "#x",
            "a:b",
            &"x".repeat(41),
        ] {
            let e = check_tag(bad).unwrap_err().to_string();
            assert!(e.contains(TAG_RULE), "{bad}: {e}");
        }
        assert!(same_tag("Release", "release") && same_tag("ÑANDÚ", "ñandú"));
        assert!(!same_tag("release", "releases"));
    }

    #[test]
    fn page_names() {
        for ok in [
            "Home",
            "Opening hours",
            "Ñandú (2026)",
            "a.b",
            "x-y_z",
            "Q&A",
        ] {
            assert!(check_page(ok).is_ok(), "{ok}");
        }
        let long = "x".repeat(101);
        for bad in [
            "",
            " Home",
            "Home ",
            ".hidden",
            "end.",
            "a/b",
            "a\\b",
            "a:b",
            "a#b",
            "a|b",
            "a^b",
            "[a]",
            "a*b",
            "a?b",
            "a\"b",
            "a<b",
            "a\nb",
            long.as_str(),
        ] {
            assert!(check_page(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn handles() {
        assert!(check_handle("arturo").is_ok());
        assert!(check_handle("claude-vaultdb_2").is_ok());
        for bad in [
            "a",
            "Arturo",
            "1abc",
            "x/y",
            "../x",
            "con",
            "a b",
            &"x".repeat(33),
        ] {
            assert!(check_handle(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn file_names_are_made_safe() {
        assert_eq!(file_name("My Photo (1).JPG").unwrap(), "My-Photo-1-.JPG");
        assert_eq!(file_name("../../etc/passwd.txt").unwrap(), "passwd.txt");
        assert_eq!(file_name(".hidden.png").unwrap(), "hidden.png");
        assert_eq!(file_name("a..b.png").unwrap(), "a.b.png");
        assert_eq!(
            file_name("informe técnico.pdf").unwrap(),
            "informe-técnico.pdf"
        );
        assert!(file_name("README").is_err());
        assert!(file_name("con.txt").is_err());
        assert!(file_name("x.").is_err());
        let long = format!("{}.mp4", "v".repeat(300));
        let n = file_name(&long).unwrap();
        assert!(n.len() <= 100 && n.ends_with(".mp4"), "{n}");
    }

    #[test]
    fn vault_paths() {
        assert!(safe_vault_path("Channels/general/Documents/01J/a.png"));
        for bad in [
            ".vaultdb/server.token",
            "a/../b",
            "a//b",
            "a/.obsidian/x",
            "",
            "a\\b",
        ] {
            assert!(!safe_vault_path(bad), "{bad}");
        }
    }
}

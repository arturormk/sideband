//! Renaming a participant's handle (D31): `sideband rename-handle`, with the server stopped.
//!
//! A participant is LoginProxy's user UUID; its handle is Sideband's, chosen once (D11). The
//! handle names its profile, `Participants/<handle>.md`, its post files
//! (`<stamp>-<seq>-<handle>.md`, D10), its scratchpad files and the folders of its removed
//! scratchpad entries (D21), and it is written as a value wherever Sideband records who did
//! something. A rename is an administrator's repair, done offline like a channel's (D16), in
//! steps that are each safe to repeat, so a rename cut short is finished by running the same
//! command again:
//!
//! 1. VaultDB `move_note` of the profile: links to it are rewritten.
//! 2. `move_note` of each file the handle names: posts and the notes moved posts left, the
//!    scratchpad files, and the folders of removed entries.
//! 3. Properties and history lines naming the old handle, in `batch`es with the revisions
//!    read: the profile's `handle` (with `renamed_from` and `renamed`, so the old name stays
//!    explained), `author` in posts, moved-post notes, earlier versions (D17), scratchpads and
//!    removed entries, `mentions`, `moved_by`, `deleted_by`, `removed_attachments[].by`, `created_by` and
//!    `updated_by` of channels, and the `by` of wiki history lines (D26). Bodies are left as
//!    written: an `@old` in a post's text is what its author wrote.
//! 4. Sideband's state, in one transaction: the sequence log's paths and drafts' authors.
//!    Read marks and uploads are kept by UUID, and need nothing.
//!
//! **Until the last step is done, the server won't start**: the state records the rename under
//! way ([`UNFINISHED`]), and only its successful end clears it. The old handle is free from
//! step 1, while posts still name it as their author; a participant choosing it meanwhile
//! would be taken for their author. Another rename waits for this one to finish.
//!
//! LoginProxy is not involved: the account and its UUID stay; from the next request on, the
//! participant is known by the new handle. Each write's revision is recorded as Sideband's
//! own, so the server, following `changes` when it starts again, does not flag them as edits
//! made outside Sideband.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use anyhow::{Context, anyhow, bail};
use serde_json::{Map, Value, json};

use crate::app::now;
use crate::config::Config;
use crate::edits::VERSION;
use crate::moves::MOVED;
use crate::names::check_handle;
use crate::participants::FOLDER;
use crate::rename::{BATCH, Options};
use crate::scratchpad::REMOVED;
use crate::state::State;
use crate::vaultdb::VaultDb;
use crate::wiki::HISTORY;

/// The state's `meta` key holding `OLD NEW` while a rename is under way.
pub const UNFINISHED: &str = "rename_handle_unfinished";

const PARTICIPANT: &str = "sideband-participant";
const POST: &str = "sideband-post";
const SCRATCHPAD: &str = "sideband-scratchpad";

fn profile_path(handle: &str) -> String {
    format!("{FOLDER}/{handle}.md")
}

/// `Channels/<ch>/Posts/<month>/<stamp>-<seq>-<old>.md` → the same with `<new>`; None for
/// any other path. The stamp has no `-` and the seq is digits, so the rest is the handle.
fn post_file(path: &str, old: &str, new: &str) -> Option<String> {
    let (dir, file) = path.rsplit_once('/')?;
    let parts: Vec<&str> = dir.split('/').collect();
    if !matches!(parts.as_slice(), ["Channels", _, "Posts", _]) {
        return None;
    }
    let (stamp, rest) = file.split_once('-')?;
    let (seq, tail) = rest.split_once('-')?;
    (!seq.is_empty() && seq.bytes().all(|b| b.is_ascii_digit()) && tail == format!("{old}.md"))
        .then(|| format!("{dir}/{stamp}-{seq}-{new}.md"))
}

/// A wiki history file with the `by` of each line of `old`'s changed to `new`
/// (`- <at> · <by> · <what>`); None if no line was `old`'s.
fn history_text(content: &str, old: &str, new: &str) -> Option<String> {
    let mut changed = false;
    let mut out = String::with_capacity(content.len());
    for line in content.split_inclusive('\n') {
        let (text, end) = match line.strip_suffix('\n') {
            Some(t) => (t, "\n"),
            None => (line, ""),
        };
        let mut parts = text.strip_prefix("- ").map(|r| r.splitn(3, " · "));
        if let Some(p) = parts.as_mut()
            && let (Some(at), Some(by), Some(what)) = (p.next(), p.next(), p.next())
            && by == old
        {
            out.push_str(&format!("- {at} · {new} · {what}{end}"));
            changed = true;
        } else {
            out.push_str(line);
        }
    }
    changed.then_some(out)
}

fn props_of(v: &Value) -> Value {
    match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
        v => v.clone(),
    }
}

/// One file or folder to move.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
struct Move {
    from: String,
    to: String,
    /// The file's revision; None for a folder.
    revision: Option<String>,
}

/// The files and folders still named by `old`: its posts' and moved-post notes' files, its
/// scratchpad files, and the folders of its removed entries.
async fn file_moves(db: &VaultDb, old: &str, new: &str) -> anyhow::Result<Vec<Move>> {
    let rows = db
        .query_all(
            "SELECT path, revision, type FROM documents
             WHERE type IN (:types) AND author = :old AND path > :after ORDER BY path",
            json!({ "old": old, "types": [POST, MOVED, SCRATCHPAD, REMOVED] }),
        )
        .await?;
    let mut moves = BTreeSet::new();
    let pad = format!("{old}.md");
    for r in rows {
        let (Some(path), Some(rev), Some(kind)) = (r[0].as_str(), r[1].as_str(), r[2].as_str())
        else {
            continue;
        };
        let parts: Vec<&str> = path.split('/').collect();
        match (kind, parts.as_slice()) {
            (POST | MOVED, _) => {
                if let Some(to) = post_file(path, old, new) {
                    moves.insert(Move {
                        from: path.into(),
                        to,
                        revision: Some(rev.into()),
                    });
                }
            }
            (SCRATCHPAD, ["Channels", ch, "Scratchpad", file]) if *file == pad => {
                moves.insert(Move {
                    from: path.into(),
                    to: format!("Channels/{ch}/Scratchpad/{new}.md"),
                    revision: Some(rev.into()),
                });
            }
            (REMOVED, ["Channels", ch, "Scratchpad", "Removed", h, _]) if *h == old => {
                moves.insert(Move {
                    from: format!("Channels/{ch}/Scratchpad/Removed/{old}"),
                    to: format!("Channels/{ch}/Scratchpad/Removed/{new}"),
                    revision: None,
                });
            }
            _ => {}
        }
    }
    Ok(moves.into_iter().collect())
}

/// Which of `paths` are files in the vault.
async fn existing(db: &VaultDb, paths: &[String]) -> anyhow::Result<HashSet<String>> {
    let mut found = HashSet::new();
    for chunk in paths.chunks(500) {
        let rows = db
            .query_all(
                "SELECT path FROM files WHERE path IN (:paths) AND path > :after ORDER BY path",
                json!({ "paths": chunk }),
            )
            .await?;
        found.extend(rows.iter().filter_map(|r| r[0].as_str().map(String::from)));
    }
    Ok(found)
}

async fn files_under(db: &VaultDb, folder: &str) -> anyhow::Result<Vec<(String, String)>> {
    // `[folder/, folder0)`: '0' follows '/'.
    let rows = db
        .query_all(
            "SELECT path, revision FROM files
             WHERE path >= :lo AND path < :hi AND path > :after ORDER BY path",
            json!({ "lo": format!("{folder}/"), "hi": format!("{folder}0") }),
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_str()?.to_string())))
        .collect())
}

/// The property changes still to make, by path, with each note's revision. `profile` is
/// where the participant's profile is now.
async fn property_plan(
    db: &VaultDb,
    old: &str,
    new: &str,
    profile: &str,
) -> anyhow::Result<BTreeMap<String, (String, Map<String, Value>)>> {
    let rows = db
        .query_all(
            "SELECT path, revision, type, properties FROM documents
             WHERE type IN (:types) AND path > :after ORDER BY path",
            json!({ "types": [POST, MOVED, VERSION, SCRATCHPAD, REMOVED,
                              crate::channels::TYPE, PARTICIPANT] }),
        )
        .await?;
    let mut plan = BTreeMap::new();
    for r in rows {
        let (Some(path), Some(rev), Some(kind)) = (r[0].as_str(), r[1].as_str(), r[2].as_str())
        else {
            continue;
        };
        let p = props_of(&r[3]);
        let is = |k: &str| p[k].as_str() == Some(old);
        let mut set = Map::new();
        if kind == PARTICIPANT {
            if path == profile && is("handle") {
                set.insert("handle".into(), json!(new));
                set.insert("renamed_from".into(), json!(old));
                set.insert("renamed".into(), json!(now()));
            }
        } else {
            for k in [
                "author",
                "moved_by",
                "deleted_by",
                "created_by",
                "updated_by",
            ] {
                if is(k) {
                    set.insert(k.into(), json!(new));
                }
            }
            if let Some(m) = p["mentions"].as_array()
                && m.iter().any(|h| h.as_str() == Some(old))
            {
                let m: Vec<Value> = m
                    .iter()
                    .map(|h| {
                        if h.as_str() == Some(old) {
                            json!(new)
                        } else {
                            h.clone()
                        }
                    })
                    .collect();
                set.insert("mentions".into(), Value::Array(m));
            }
            if let Some(a) = p["removed_attachments"].as_array()
                && a.iter().any(|x| x["by"].as_str() == Some(old))
            {
                let a: Vec<Value> = a
                    .iter()
                    .map(|x| {
                        let mut x = x.clone();
                        if x["by"].as_str() == Some(old) {
                            x["by"] = json!(new);
                        }
                        x
                    })
                    .collect();
                set.insert("removed_attachments".into(), Value::Array(a));
            }
        }
        if !set.is_empty() {
            plan.insert(path.to_string(), (rev.to_string(), set));
        }
    }
    Ok(plan)
}

/// Wiki history files with lines of `old`'s: path → (revision, the file rewritten).
async fn history_plan(
    db: &VaultDb,
    old: &str,
    new: &str,
) -> anyhow::Result<BTreeMap<String, (String, String)>> {
    let rows = db
        .query_all(
            "SELECT path FROM documents WHERE type = :t AND path > :after ORDER BY path",
            json!({ "t": HISTORY }),
        )
        .await?;
    let mut plan = BTreeMap::new();
    for r in rows {
        let Some(path) = r[0].as_str() else { continue };
        let n = match db
            .call("read_note", json!({ "path": path, "part": "all" }))
            .await
        {
            Ok(n) => n,
            Err(e) if e.kind() == "not_found" => continue,
            Err(e) => return Err(e.into()),
        };
        let (Some(content), Some(rev)) = (n["content"].as_str(), n["revision"].as_str()) else {
            continue;
        };
        if let Some(text) = history_text(content, old, new) {
            plan.insert(path.to_string(), (rev.to_string(), text));
        }
    }
    Ok(plan)
}

/// The log's posts whose files still carry `old` in their names, and are already at the new
/// name in the vault: (old path, new path).
async fn log_moves(
    st: &State,
    db: &VaultDb,
    old: &str,
    new: &str,
) -> anyhow::Result<Vec<(String, String)>> {
    let pairs: Vec<(String, String)> = st
        .log_paths_ending(&format!("-{old}.md"))?
        .into_iter()
        .filter_map(|p| post_file(&p, old, new).map(|n| (p, n)))
        .collect();
    let all: Vec<String> = pairs
        .iter()
        .flat_map(|(a, b)| [a.clone(), b.clone()])
        .collect();
    let there = existing(db, &all).await?;
    Ok(pairs
        .into_iter()
        .filter(|(a, b)| there.contains(b) && !there.contains(a))
        .collect())
}

fn record_move(st: &State, r: &Value, to: &str) -> anyhow::Result<usize> {
    let at = now();
    if let Some(rev) = r["revision"].as_str() {
        st.own_write(to, rev, &at)?;
    }
    let updated = r["updated_notes"].as_array().cloned().unwrap_or_default();
    for n in &updated {
        if let (Some(p), Some(rev)) = (n["path"].as_str(), n["revision"].as_str()) {
            st.own_write(p, rev, &at)?;
        }
    }
    Ok(updated.len())
}

/// Rename the handle `old` to `new`. The caller holds the state lock: no server is running.
/// Returns a report, one line per thing done or found.
pub async fn rename_handle(
    cfg: &Config,
    old: &str,
    new: &str,
    opts: Options,
) -> anyhow::Result<Vec<String>> {
    check_handle(new)?;
    check_handle(old).map_err(|_| anyhow!("there is no participant {old}"))?;
    if old == new {
        bail!("the handle is already {new}");
    }
    let st = State::open(&cfg.server.state)
        .with_context(|| format!("opening {}", cfg.server.state.display()))?;
    let db = VaultDb::connect(&cfg.vaultdb.url, cfg.token_source())
        .await
        .with_context(|| format!("reaching VaultDB at {}", cfg.vaultdb.url))?;
    if !st.pending()?.is_empty() || !st.in_flight_writes()?.is_empty() {
        bail!(
            "Sideband's state has unfinished writes: start the server once (it recovers them \
             at startup), stop it, and run this again"
        );
    }

    let marker = format!("{old} {new}");
    if let Some(m) = st.get_meta(UNFINISHED)?
        && m != marker
    {
        bail!("the rename of {m:?} (old, new) is unfinished: run it again to finish it first");
    }

    let mut report = vec![];
    let (old_profile, new_profile) = (profile_path(old), profile_path(new));
    let participant =
        |n: Option<Value>| n.filter(|n| n["properties"]["type"].as_str() == Some(PARTICIPANT));
    let at_old = participant(db.read_note(&old_profile).await?);
    let at_new = db.read_note(&new_profile).await?;
    let move_profile = match (at_old, at_new) {
        (Some(o), None) => {
            let h = o["properties"]["handle"].as_str().unwrap_or("");
            if h != old {
                bail!("{old_profile} says its handle is {h:?}, not {old}: repair it first");
            }
            o["revision"].as_str().map(String::from)
        }
        (None, Some(n)) => {
            let p = &n["properties"];
            let h = p["handle"].as_str();
            let begun = p["type"].as_str() == Some(PARTICIPANT)
                && (h == Some(old) || (h == Some(new) && p["renamed_from"].as_str() == Some(old)));
            if !begun {
                bail!("{new} is taken");
            }
            None
        }
        (Some(_), Some(_)) => bail!("{new} is taken"),
        (None, None) => bail!("there is no participant {old}"),
    };
    let profile = if move_profile.is_some() {
        &old_profile
    } else {
        &new_profile
    };

    if opts.dry_run {
        let moves = file_moves(&db, old, new).await?;
        let plan = property_plan(&db, old, new, profile).await?;
        let history = history_plan(&db, old, new).await?;
        let log = st
            .log_paths_ending(&format!("-{old}.md"))?
            .iter()
            .filter(|p| post_file(p, old, new).is_some())
            .count();
        if move_profile.is_some() {
            report.push(format!("would move {old_profile} to {new_profile}"));
        }
        let folders = moves.iter().filter(|m| m.revision.is_none()).count();
        report.push(format!(
            "would rename {} file(s) and {folders} folder(s) of removed scratchpad entries",
            moves.len() - folders
        ));
        report.push(format!("would change properties in {} note(s)", plan.len()));
        report.push(format!(
            "would change lines in {} wiki history file(s)",
            history.len()
        ));
        report.push(format!(
            "would change Sideband's state: {log} post(s) in the log, {} draft(s)",
            st.drafts_by(old)?
        ));
        return Ok(report);
    }

    // From here until the end, the server won't start (the old handle is free).
    st.set_meta(UNFINISHED, &marker)?;

    // 1. The profile.
    if let Some(rev) = &move_profile {
        let r = db
            .write(
                "move_note",
                json!({ "path": old_profile, "new_path": new_profile, "expected_revision": rev,
                        "allow_unfixed_links": opts.allow_unfixed_links }),
            )
            .await
            .with_context(|| format!("moving {old_profile} to {new_profile}"))?;
        let links = record_move(&st, &r, &new_profile)?;
        report.push(format!(
            "moved {old_profile} to {new_profile}; links rewritten in {links} note(s)"
        ));
    } else {
        report.push(format!(
            "{new_profile} is {old}'s profile: finishing a rename begun before"
        ));
    }

    // 2. Files and folders the handle names.
    let moves = file_moves(&db, old, new).await?;
    let (mut files, mut folders) = (0, 0);
    for m in &moves {
        if m.revision.is_none() && !files_under(&db, &m.to).await?.is_empty() {
            bail!(
                "{} holds files already: move them by hand, then run this again",
                m.to
            );
        }
        let mut args = json!({ "path": m.from, "new_path": m.to,
                               "allow_unfixed_links": opts.allow_unfixed_links });
        if let Some(rev) = &m.revision {
            args["expected_revision"] = json!(rev);
        }
        let r = db.write("move_note", args).await.with_context(|| {
            format!(
                "moving {} to {} (run the command again to finish)",
                m.from, m.to
            )
        })?;
        record_move(&st, &r, &m.to)?;
        if m.revision.is_some() {
            files += 1;
        } else {
            let at = now();
            for (p, rev) in files_under(&db, &m.to).await? {
                st.own_write(&p, &rev, &at)?;
            }
            folders += 1;
        }
        for mention in r["other_mentions"].as_array().into_iter().flatten() {
            report.push(format!(
                "still names the old path (not changed): {}:{}: {}",
                mention["path"].as_str().unwrap_or(""),
                mention["line"],
                mention["text"].as_str().unwrap_or("").trim()
            ));
        }
        for u in r["unfixed_links"].as_array().into_iter().flatten() {
            report.push(format!("link left pointing nowhere: {u}"));
        }
    }
    report.push(format!(
        "renamed {files} file(s) and {folders} folder(s) of removed scratchpad entries"
    ));

    // 3. Properties and wiki history lines.
    let plan = property_plan(&db, old, new, &new_profile).await?;
    let history = history_plan(&db, old, new).await?;
    let mut steps: Vec<Value> = plan
        .iter()
        .map(|(path, (rev, set))| {
            json!({ "op": "update_properties", "path": path,
                    "expected_revision": rev, "set": set })
        })
        .collect();
    steps.extend(history.iter().map(|(path, (rev, text))| {
        json!({ "op": "replace_note", "path": path,
                "expected_revision": rev, "content": text })
    }));
    for chunk in steps.chunks(BATCH) {
        let r = db.write("batch", json!({ "steps": chunk })).await.context(
            "changing properties (a note changed meanwhile? run the command again to finish)",
        )?;
        let at = now();
        for f in r["files"].as_array().into_iter().flatten() {
            if let (Some(p), Some(rev)) = (f["path"].as_str(), f["revision"].as_str()) {
                st.own_write(p, rev, &at)?;
            }
        }
    }
    report.push(format!(
        "changed properties naming {old} in {} note(s), and lines in {} wiki history file(s)",
        plan.len(),
        history.len()
    ));

    // 4. Sideband's state.
    let log = log_moves(&st, &db, old, new).await?;
    let drafts = st.drafts_by(old)?;
    if move_profile.is_none()
        && moves.is_empty()
        && steps.is_empty()
        && log.is_empty()
        && drafts == 0
    {
        st.clear_meta(UNFINISHED)?;
        bail!(
            "there is no participant {old}: {new} was renamed from it, and nothing names it any more"
        );
    }
    let [posts, drafts] = st.rename_handle(old, new, &log)?;
    st.clear_meta(UNFINISHED)?;
    report.push(format!(
        "Sideband's state: {posts} post(s) in the log, {drafts} draft(s)"
    ));
    report.push(format!(
        "renamed {old} to {new}. Its LoginProxy account and tokens are unchanged; mentions of \
         @{old} in text stay as written."
    ));
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn post_files() {
        let p = "Channels/general/Posts/2026-12/20261220T155040Z-000002-vaultdb-dev.md";
        assert_eq!(
            post_file(p, "vaultdb-dev", "claude").as_deref(),
            Some("Channels/general/Posts/2026-12/20261220T155040Z-000002-claude.md")
        );
        // Only the whole handle: `dev` is not `vaultdb-dev`.
        assert_eq!(post_file(p, "dev", "x"), None);
        assert_eq!(post_file(p, "000002-vaultdb-dev", "x"), None);
        assert_eq!(
            post_file(
                "Channels/general/Scratchpad/vaultdb-dev.md",
                "vaultdb-dev",
                "x"
            ),
            None
        );
        assert_eq!(
            post_file("Notes/20261220T155040Z-000002-ana.md", "ana", "x"),
            None
        );
    }

    #[test]
    fn history_lines() {
        let h = "---\ntype: sideband-wiki-history\n---\n\
                 - 2026-12-20T10:00:00Z · ana · saved v1\n\
                 - 2026-12-20T11:00:00Z · anabel · saved v2\n\
                 - 2026-12-20T12:00:00Z · ana · retitled \"A · B\" to \"C\"\n";
        let out = history_text(h, "ana", "ann").unwrap();
        assert_eq!(
            out,
            "---\ntype: sideband-wiki-history\n---\n\
             - 2026-12-20T10:00:00Z · ann · saved v1\n\
             - 2026-12-20T11:00:00Z · anabel · saved v2\n\
             - 2026-12-20T12:00:00Z · ann · retitled \"A · B\" to \"C\"\n"
        );
        assert_eq!(history_text(h, "bob", "x"), None);
    }
}

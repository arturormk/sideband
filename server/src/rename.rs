//! Renaming a channel (D16): `sideband rename-channel`, with the server stopped.
//!
//! A channel's name is its folder, `Channels/<name>/`, and it is written into its posts,
//! scratchpads and the notes posts moved out of it leave (D10, D13, D14), and into Sideband's
//! state. A rename is an administrator's repair, done offline, in steps that are each safe to
//! repeat, so a rename cut short is finished by running the same command again:
//!
//! 1. VaultDB `move_note` of the folder: every file moves and every link to one is rewritten,
//!    in one transaction.
//! 2. Properties naming the old channel set to the new one, in `batch`es: `name` in
//!    `_channel.md` (with `renamed_from` and `renamed`), `channel` in its posts, moved-post
//!    notes, posts' earlier versions (D17) and scratchpads, `moved_to_channel` in notes left in other channels, and
//!    `moved_from` in posts moved out of it; participants' own layouts (D24) carry its entry
//!    over to the new name.
//! 3. The sequence log, drafts and uploads in Sideband's state, in one transaction.
//!
//! Each write's revision is recorded as Sideband's own, so the server, following `changes`
//! when it starts again, does not flag them as edits made outside Sideband.

use std::collections::BTreeMap;

use anyhow::{Context, bail};
use serde_json::{Value, json};

use crate::app::now;
use crate::channels::{TYPE, path_of};
use crate::config::Config;
use crate::edits::VERSION;
use crate::layout;
use crate::moves::MOVED;
use crate::names::check_channel;
use crate::posts::channel_dir;
use crate::state::State;
use crate::vaultdb::VaultDb;

/// Steps per `batch` (VaultDB takes up to 1000).
pub(crate) const BATCH: usize = 500;

#[derive(Debug, Default, Clone, Copy)]
pub struct Options {
    /// Report what would change; change nothing.
    pub dry_run: bool,
    /// Move even if some links to the folder's files can't be rewritten exactly.
    pub allow_unfixed_links: bool,
}

/// `[lo, hi)`: the paths under `Channels/<name>/` ('0' follows '/').
fn range(channel: &str) -> (String, String) {
    let d = channel_dir(channel);
    (format!("{d}/"), format!("{d}0"))
}

async fn files_under(db: &VaultDb, channel: &str) -> anyhow::Result<Vec<(String, String)>> {
    let (lo, hi) = range(channel);
    let rows = db
        .query_all(
            "SELECT path, revision FROM files
             WHERE path >= :lo AND path < :hi AND path > :after ORDER BY path",
            json!({ "lo": lo, "hi": hi }),
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_str()?.to_string())))
        .collect())
}

/// A channel description at `Channels/<name>/_channel.md`, as VaultDB returns it.
async fn description(db: &VaultDb, channel: &str) -> anyhow::Result<Option<Value>> {
    Ok(db
        .read_note(&path_of(channel))
        .await?
        .filter(|n| n["properties"]["type"].as_str() == Some(TYPE)))
}

/// The property changes still to make, by path, with each note's revision.
async fn property_plan(
    db: &VaultDb,
    old: &str,
    new: &str,
) -> anyhow::Result<BTreeMap<String, (String, serde_json::Map<String, Value>)>> {
    let rows = db
        .query_all(
            "SELECT path, revision, type, channel, name, moved_to_channel, moved_from
             FROM documents
             WHERE type IN (:types)
               AND (channel = :old OR name = :old OR moved_to_channel = :old OR moved_from = :old)
               AND path > :after
             ORDER BY path",
            json!({ "old": old,
                    "types": ["sideband-post", MOVED, VERSION, "sideband-scratchpad", crate::scratchpad::REMOVED, TYPE] }),
        )
        .await?;
    let (lo, hi) = range(new);
    let desc = path_of(new);
    let mut plan = BTreeMap::new();
    for r in rows {
        let s = |i: usize| r[i].as_str().unwrap_or("");
        let (path, kind) = (s(0), s(2));
        let inside = path >= lo.as_str() && path < hi.as_str();
        let mut set = serde_json::Map::new();
        if path == desc && kind == TYPE && s(4) == old {
            set.insert("name".into(), json!(new));
            set.insert("renamed_from".into(), json!(old));
            set.insert("renamed".into(), json!(now()));
        }
        // Earlier versions (D17) are filed outside channels (D18) but name the channel too.
        if (inside || kind == VERSION) && kind != TYPE && s(3) == old {
            set.insert("channel".into(), json!(new));
        }
        if kind == MOVED && s(5) == old {
            set.insert("moved_to_channel".into(), json!(new));
        }
        if kind == "sideband-post" && s(6) == old {
            set.insert("moved_from".into(), json!(new));
        }
        if !set.is_empty() {
            plan.insert(path.to_string(), (s(1).to_string(), set));
        }
    }
    // Participants' own layouts (D24) know the channel by name too.
    let rows = db
        .query_all(
            "SELECT path, revision, properties FROM documents
             WHERE folder = :folder AND type = 'sideband-participant' AND path > :after
             ORDER BY path",
            json!({ "folder": crate::participants::FOLDER }),
        )
        .await?;
    for r in rows {
        let props: Value = match &r[2] {
            Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
            v => v.clone(),
        };
        let (l, _) = layout::parse(&props[layout::PROPERTY]);
        if let (Some(l), Some(path), Some(rev)) =
            (l.renamed(old, new), r[0].as_str(), r[1].as_str())
        {
            let mut set = serde_json::Map::new();
            set.insert(layout::PROPERTY.into(), l.to_value());
            plan.insert(path.to_string(), (rev.to_string(), set));
        }
    }
    Ok(plan)
}

/// Rename channel `old` to `new`. The caller holds the state lock: no server is running.
/// Returns a report, one line per thing done or found.
pub async fn rename_channel(
    cfg: &Config,
    old: &str,
    new: &str,
    opts: Options,
) -> anyhow::Result<Vec<String>> {
    check_channel(new)?;
    if old == new {
        bail!("the channel is already called {new}");
    }
    if cfg.server.channels.iter().any(|c| c == old) {
        bail!(
            "{old} is in the configuration's [server] channels: replace it with {new} there \
             first, or the server would create an empty {old} again when it starts"
        );
    }
    let st = State::open(&cfg.server.state)
        .with_context(|| format!("opening {}", cfg.server.state.display()))?;
    let db = VaultDb::connect(&cfg.vaultdb.url, cfg.token_source())
        .await
        .with_context(|| format!("reaching VaultDB at {}", cfg.vaultdb.url))?;

    // Sideband's state settled: nothing pending from a crash, no upload under way.
    if !st.pending()?.is_empty() || !st.in_flight_writes()?.is_empty() {
        bail!(
            "Sideband's state has unfinished writes: start the server once (it recovers them \
             at startup), stop it, and run this again"
        );
    }
    let (old_dir, new_dir) = (
        format!("{}/", channel_dir(old)),
        format!("{}/", channel_dir(new)),
    );
    let uploading = st.open_uploads_under(&old_dir)?;
    if uploading > 0 {
        bail!(
            "{uploading} upload(s) to {old} are still open; they finish or are discarded with \
             their drafts when the server runs"
        );
    }

    let mut report = vec![];
    let old_files = files_under(&db, old).await?;
    let new_files = files_under(&db, new).await?;
    let move_folder = match (old_files.is_empty(), new_files.is_empty()) {
        (false, true) => {
            if description(&db, old).await?.is_none() {
                bail!("{} is not a channel description", path_of(old));
            }
            true
        }
        (true, false) => {
            if description(&db, new).await?.is_none() {
                bail!("there is no channel {old}, and {new_dir} is not a channel");
            }
            report.push(format!(
                "{old_dir} is empty and {new_dir} is a channel: finishing a rename begun before"
            ));
            false
        }
        (false, false) => {
            bail!("both {old_dir} and {new_dir} hold files: {new} is taken (it may be archived)")
        }
        (true, true) => bail!("there is no channel {old}"),
    };

    let state_rows = st.channel_rows(old, &old_dir)?;
    if opts.dry_run {
        let (lo, hi) = range(old);
        let links = db
            .query_all(
                "SELECT path FROM links
                 WHERE resolved >= :lo AND resolved < :hi
                   AND NOT (path >= :lo AND path < :hi) AND path > :after
                 ORDER BY path",
                json!({ "lo": lo, "hi": hi }),
            )
            .await?;
        let mut linking: Vec<&str> = links.iter().filter_map(|r| r[0].as_str()).collect();
        linking.dedup();
        // The notes as they are, still in the old folder.
        let plan = property_plan(&db, old, old).await?;
        report.push(format!(
            "would move {} file(s) from {old_dir} to {new_dir}",
            old_files.len()
        ));
        report.push(format!(
            "would rewrite {} link(s) to them in {} note(s) outside the folder",
            links.len(),
            linking.len()
        ));
        report.push(format!("would change properties in {} note(s)", plan.len()));
        report.push(format!(
            "would change Sideband's state: {} post(s) in the log, {} draft(s), {} draft \
             file(s), {} upload(s)",
            state_rows[0], state_rows[1], state_rows[2], state_rows[3]
        ));
        return Ok(report);
    }

    // 1. The folder.
    if move_folder {
        let r = db
            .write(
                "move_note",
                json!({ "path": channel_dir(old), "new_path": channel_dir(new),
                        "allow_unfixed_links": opts.allow_unfixed_links }),
            )
            .await
            .with_context(|| format!("moving {old_dir} to {new_dir}"))?;
        let at = now();
        let updated = r["updated_notes"].as_array().cloned().unwrap_or_default();
        for n in &updated {
            if let (Some(p), Some(rev)) = (n["path"].as_str(), n["revision"].as_str()) {
                st.own_write(p, rev, &at)?;
            }
        }
        report.push(format!(
            "moved {} file(s) from {old_dir} to {new_dir}; links rewritten in {} note(s)",
            r["files_moved"],
            updated.len()
        ));
        for m in r["other_mentions"].as_array().into_iter().flatten() {
            report.push(format!(
                "still names the old path (not changed): {}:{}: {}",
                m["path"].as_str().unwrap_or(""),
                m["line"],
                m["text"].as_str().unwrap_or("").trim()
            ));
        }
        for u in r["unfixed_links"].as_array().into_iter().flatten() {
            report.push(format!("link left pointing nowhere: {u}"));
        }
        if let Some(w) = r["warning"].as_str() {
            report.push(format!("VaultDB: {w}"));
        }
        if let Some(c) = r["preserved_external_copies"]
            .as_array()
            .filter(|c| !c.is_empty())
        {
            report.push(format!(
                "another program saved notes during the move; its versions are kept in: {}",
                Value::Array(c.clone())
            ));
        }
    }

    // 2. Properties.
    let plan = property_plan(&db, old, new).await?;
    if !move_folder && plan.is_empty() && state_rows.iter().all(|n| *n == 0) {
        bail!("there is no channel {old}: nothing names it");
    }
    // Every file in the new folder as it is now: the move's (or an earlier run's) result.
    let at = now();
    for (p, rev) in files_under(&db, new).await? {
        st.own_write(&p, &rev, &at)?;
    }
    let entries: Vec<_> = plan.into_iter().collect();
    let mut changed = 0;
    for chunk in entries.chunks(BATCH) {
        let steps: Vec<Value> = chunk
            .iter()
            .map(|(path, (rev, set))| {
                json!({ "op": "update_properties", "path": path,
                        "expected_revision": rev, "set": set })
            })
            .collect();
        let r = db.write("batch", json!({ "steps": steps })).await.context(
            "changing properties (a note changed meanwhile? run the command again to finish)",
        )?;
        let at = now();
        for f in r["files"].as_array().into_iter().flatten() {
            if let (Some(p), Some(rev)) = (f["path"].as_str(), f["revision"].as_str()) {
                st.own_write(p, rev, &at)?;
            }
        }
        changed += chunk.len();
    }
    report.push(format!(
        "changed properties naming {old} in {changed} note(s)"
    ));

    // 3. Sideband's state.
    let [posts, drafts, files, uploads] = st.rename_channel(old, new, &old_dir, &new_dir)?;
    report.push(format!(
        "Sideband's state: {posts} post(s) in the log, {drafts} draft(s), {files} draft \
         file(s), {uploads} upload(s)"
    ));
    report.push(format!(
        "renamed {old} to {new}. Participants and agents that use the name {old} (bookmarks, \
         instructions, scripts) need the new one."
    ));
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn folder_ranges() {
        let (lo, hi) = range("general");
        assert_eq!(
            (lo.as_str(), hi.as_str()),
            ("Channels/general/", "Channels/general0")
        );
        for inside in [
            "Channels/general/_channel.md",
            "Channels/general/Posts/x/y.md",
        ] {
            assert!(inside >= lo.as_str() && inside < hi.as_str());
        }
        for outside in [
            "Channels/general-2/_channel.md",
            "Channels/general.md",
            "Channels/gen",
        ] {
            assert!(
                !(outside >= lo.as_str() && outside < hi.as_str()),
                "{outside}"
            );
        }
    }
}

//! Refiling attachments and earlier versions outside channels (D18): `sideband refile`, with
//! the server stopped.
//!
//! Before D18 a post's attachments went to `Channels/<ch>/Documents/<id>/` and its earlier
//! versions to `Channels/<ch>/Versions/<id>/`, so a post moved to another channel (D14) left
//! them under a channel it was no longer in. Now they are `Attachments/<YYYY-MM>/<id>/` and
//! `Versions/<YYYY-MM>/<id>/`, the month the id (a ULID) was made, and never move. This
//! command moves the old folders there, one VaultDB `move_note` each: the files move and
//! every link to them (posts' `attachments` and `versions`, embeds in bodies, links in other
//! notes) is rewritten in one transaction. Draft files and uploads in Sideband's state follow.
//! The emptied `Documents` and `Versions` folders go to the vault's `.trash`.
//!
//! Each folder is its own step, so a run cut short is finished by running it again. Every
//! write's revision is recorded as Sideband's own, so the restarted server's `changes`
//! follower does not flag them as edits made outside Sideband.

use anyhow::{Context, bail};
use serde_json::json;

use crate::app::now;
use crate::config::Config;
use crate::edits::versions_dir;
use crate::posts::attachments_dir;
use crate::state::State;
use crate::vaultdb::VaultDb;

#[derive(Debug, Default, Clone, Copy)]
pub struct Options {
    /// Report what would change; change nothing.
    pub dry_run: bool,
    /// Move even if some links to the files can't be rewritten exactly.
    pub allow_unfixed_links: bool,
}

/// An old folder and where it goes.
#[derive(Debug, PartialEq)]
struct Folder {
    from: String,
    to: String,
}

/// The old folders among the vault's paths, in order, each once.
fn folders<'a>(paths: impl IntoIterator<Item = &'a str>) -> Vec<Folder> {
    let mut out: Vec<Folder> = vec![];
    for p in paths {
        let parts: Vec<&str> = p.split('/').collect();
        let (ch, kind, id) = match parts.as_slice() {
            ["Channels", ch, kind @ ("Documents" | "Versions"), id, _, ..] => (*ch, *kind, *id),
            _ => continue,
        };
        let from = format!("Channels/{ch}/{kind}/{id}");
        if out.iter().any(|f| f.from == from) {
            continue;
        }
        let to = if kind == "Documents" {
            attachments_dir(id)
        } else {
            versions_dir(id)
        };
        out.push(Folder { from, to });
    }
    out
}

async fn paths_under(db: &VaultDb, dir: &str) -> anyhow::Result<Vec<(String, String)>> {
    let rows = db
        .query_all(
            "SELECT path, revision FROM files
             WHERE path >= :lo AND path < :hi AND path > :after ORDER BY path",
            json!({ "lo": format!("{dir}/"), "hi": format!("{dir}0") }),
        )
        .await?;
    Ok(rows
        .iter()
        .filter_map(|r| Some((r[0].as_str()?.to_string(), r[1].as_str()?.to_string())))
        .collect())
}

/// Move every old attachment and version folder to its place. The caller holds the state
/// lock: no server is running. Returns a report, one line per thing done or found.
pub async fn refile(cfg: &Config, opts: Options) -> anyhow::Result<Vec<String>> {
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
    let uploading = st.open_uploads_under("Channels/")?;
    if uploading > 0 {
        bail!(
            "{uploading} upload(s) into channel folders are still open; they finish or are \
             discarded with their drafts when the server runs"
        );
    }

    let all = paths_under(&db, "Channels").await?;
    let todo = folders(all.iter().map(|(p, _)| p.as_str()));
    let mut report = vec![];
    if todo.is_empty() {
        report.push("nothing to refile: no Documents or Versions folders in channels".into());
    }
    let (mut moved, mut skipped) = (0, 0);
    for f in &todo {
        if opts.dry_run {
            report.push(format!("would move {}/ to {}/", f.from, f.to));
            continue;
        }
        if !paths_under(&db, &f.to).await?.is_empty() {
            report.push(format!(
                "{}/ not moved: {}/ already holds files (look at both by hand)",
                f.from, f.to
            ));
            skipped += 1;
            continue;
        }
        let r = match db
            .write(
                "move_note",
                json!({ "path": f.from, "new_path": f.to,
                        "allow_unfixed_links": opts.allow_unfixed_links }),
            )
            .await
        {
            Ok(r) => r,
            Err(e) => {
                report.push(format!("{}/ not moved: {e}", f.from));
                skipped += 1;
                continue;
            }
        };
        let at = now();
        for n in r["updated_notes"].as_array().into_iter().flatten() {
            if let (Some(p), Some(rev)) = (n["path"].as_str(), n["revision"].as_str()) {
                st.own_write(p, rev, &at)?;
            }
        }
        for (p, rev) in paths_under(&db, &f.to).await? {
            st.own_write(&p, &rev, &at)?;
        }
        let [files, uploads] = st.refile(&format!("{}/", f.from), &format!("{}/", f.to))?;
        let links: usize = r["updated_notes"].as_array().map_or(0, |ns| {
            ns.iter()
                .map(|n| n["links"].as_array().map_or(0, Vec::len))
                .sum()
        });
        let mut line = format!(
            "moved {}/ to {}/: {} file(s), {links} link(s) rewritten",
            f.from, f.to, r["files_moved"]
        );
        if files + uploads > 0 {
            line.push_str(&format!(
                "; draft files {files}, uploads {uploads} in the state"
            ));
        }
        report.push(line);
        for u in r["unfixed_links"].as_array().into_iter().flatten() {
            report.push(format!("  link left pointing nowhere: {u}"));
        }
        for m in r["other_mentions"].as_array().into_iter().flatten() {
            report.push(format!(
                "  still names the old path (not changed): {}:{}: {}",
                m["path"].as_str().unwrap_or(""),
                m["line"],
                m["text"].as_str().unwrap_or("").trim()
            ));
        }
        if let Some(w) = r["warning"].as_str() {
            report.push(format!("  VaultDB: {w}"));
        }
        moved += 1;
    }

    // The emptied Documents and Versions folders, to the trash.
    let mut parents: Vec<String> = todo
        .iter()
        .filter_map(|f| f.from.rsplit_once('/').map(|(d, _)| d.to_string()))
        .collect();
    parents.sort();
    parents.dedup();
    for dir in parents {
        if opts.dry_run {
            continue;
        }
        if !paths_under(&db, &dir).await?.is_empty() {
            report.push(format!("{dir}/ still holds files: kept"));
            continue;
        }
        match db.write("delete_note", json!({ "path": dir })).await {
            Ok(_) => report.push(format!("{dir}/ was empty: moved to the trash")),
            Err(e) => report.push(format!("{dir}/ is empty but stays: {e}")),
        }
    }
    if !opts.dry_run {
        report.push(format!(
            "refiled {moved} folder(s){}",
            if skipped > 0 {
                format!("; {skipped} not moved (run again, or see above)")
            } else {
                String::new()
            }
        ));
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn old_folders_and_their_places() {
        let id = ulid::Ulid::from_datetime(
            chrono::DateTime::parse_from_rfc3339("2025-12-03T10:00:00Z")
                .unwrap()
                .with_timezone(&chrono::Utc)
                .into(),
        )
        .to_string();
        let a = format!("Channels/general/Documents/{id}/scan.pdf");
        let b = format!("Channels/general/Documents/{id}/notes.md");
        let v = format!("Channels/lab/Versions/{id}/v1.md");
        let paths = [
            "Channels/general/_channel.md",
            "Channels/general/Posts/2025-12/x.md",
            a.as_str(),
            b.as_str(),
            "Channels/general/Documents/stray.pdf",
            v.as_str(),
        ];
        assert_eq!(
            folders(paths),
            vec![
                Folder {
                    from: format!("Channels/general/Documents/{id}"),
                    to: format!("Attachments/2025-12/{id}"),
                },
                Folder {
                    from: format!("Channels/lab/Versions/{id}"),
                    to: format!("Versions/2025-12/{id}"),
                },
            ]
        );
    }
}

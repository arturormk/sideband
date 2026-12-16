//! Scratchpad entries under concurrent edits.
//!
//! One scratchpad file per author per channel (C19). An entry is a `##` section, identified
//! by its heading text. Sideband changes an entry with `edit_body` `replace_section` and the
//! revision it last saw. Meanwhile an "Obsidian" writer rewrites other entries of the same
//! file directly on disk (read, change, write in place), as an editor saves.
//!
//! On a 409 Sideband re-reads: if its entry is as Sideband last wrote it, the other change
//! was elsewhere and the edit is applied again on the new revision; if the entry itself
//! changed, that is an entry conflict, reported and never overwritten.

use std::collections::HashMap;
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use serde_json::json;
use store_lab::vaultdb::VaultDb;

use crate::workload::Rng;

const PATH: &str = "Channels/sideband-dev/Scratchpad/agent-build.md";
const ENTRIES: usize = 10;

fn title(k: usize) -> String {
    format!("Entry {k}")
}

/// The text of `## <title>` up to the next heading of level 1 or 2.
pub fn section(body: &str, title: &str) -> Option<String> {
    let head = format!("## {title}");
    let mut lines = body.lines();
    lines.by_ref().find(|l| l.trim_end() == head)?;
    let text: Vec<&str> = lines
        .take_while(|l| !(l.starts_with("# ") || l.starts_with("## ")))
        .collect();
    Some(text.join("\n").trim().to_string())
}

fn initial() -> String {
    let mut s = String::from(
        "---\ntype: sideband-scratchpad\nchannel: sideband-dev\nauthor: agent-build\n---\n",
    );
    for k in 0..ENTRIES {
        s.push_str(&format!("\n## {}\n\nstart {k}\n", title(k)));
    }
    s
}

#[derive(Default)]
struct Tally {
    updates: u64,
    conflicts_409: u64,
    reapplied: u64,
    entry_conflicts: u64,
    preserved_copies: u64,
    copies_in_errors: u64,
    messages: std::collections::BTreeMap<String, u64>,
    ms: Vec<f64>,
}

/// Sideband's update of one entry. Returns false on an entry conflict.
async fn update(
    db: &VaultDb,
    rev: &mut String,
    mine: &mut HashMap<usize, String>,
    k: usize,
    text: &str,
    t: &mut Tally,
) -> anyhow::Result<bool> {
    let start = Instant::now();
    loop {
        let r = db
            .write(
                "edit_body",
                json!({"path": PATH, "expected_revision": rev,
                       "edits": [{"op": "replace_section", "heading": format!("## {}", title(k)),
                                  "text": text}]}),
            )
            .await;
        match r {
            Ok(v) => {
                *rev = v["revision"].as_str().unwrap().to_string();
                if !v["preserved_external_copy"].is_null() {
                    t.preserved_copies += 1;
                }
                t.preserved_copies += v["preserved_external_copies"]
                    .as_array()
                    .map_or(0, |a| a.len() as u64);
                mine.insert(k, text.to_string());
                t.updates += 1;
                t.ms.push(start.elapsed().as_secs_f64() * 1e3);
                return Ok(true);
            }
            Err(e) if e.kind() == "conflict" => {
                t.conflicts_409 += 1;
                t.copies_in_errors += e.conflict_copies().len() as u64;
                let m = e
                    .to_string()
                    .split(" (expected")
                    .next()
                    .unwrap_or("")
                    .to_string();
                *t.messages.entry(m).or_default() += 1;
                let n = db.call("read_note", json!({"path": PATH})).await?;
                *rev = n["revision"].as_str().unwrap().to_string();
                let now = section(n["content"].as_str().unwrap(), &title(k));
                if now.as_deref() == mine.get(&k).map(|s| s.as_str()) {
                    t.reapplied += 1; // someone changed another entry: apply again
                } else {
                    // Reported to the author; their entry now reads as found.
                    t.entry_conflicts += 1;
                    mine.insert(k, now.unwrap_or_default());
                    return Ok(false);
                }
            }
            Err(e) => return Err(e.into()),
        }
    }
}

pub async fn run(db: &VaultDb, vault: &Path, updates: usize) -> anyhow::Result<()> {
    let file = vault.join(PATH);
    // Start from a known file.
    match db.call("read_note", json!({"path": PATH})).await {
        Ok(n) => {
            db.write(
                "replace_note",
                json!({"path": PATH, "expected_revision": n["revision"], "content": initial()}),
            )
            .await?;
        }
        Err(_) => {
            let full = initial();
            let body = full.split_once("---\n\n").map(|x| x.1).unwrap_or(&full);
            db.write(
                "create_note",
                json!({"path": PATH,
                       "properties": {"type": "sideband-scratchpad", "channel": "sideband-dev",
                                      "author": "agent-build"},
                       "body": format!("\n{body}")}),
            )
            .await?;
        }
    }
    let n = db.call("read_note", json!({"path": PATH})).await?;
    let mut rev = n["revision"].as_str().unwrap().to_string();
    let mut mine: HashMap<usize, String> = (0..5).map(|k| (k, format!("start {k}"))).collect();

    // Phase 1: Sideband updates entries 0–4 while "Obsidian" rewrites entries 5–9.
    let stop = Arc::new(AtomicBool::new(false));
    let ext_last: Arc<Mutex<HashMap<usize, String>>> = Default::default();
    let ext_writes = Arc::new(AtomicU64::new(0));
    let ext = {
        let (stop, last, writes, file) = (
            stop.clone(),
            ext_last.clone(),
            ext_writes.clone(),
            file.clone(),
        );
        std::thread::spawn(move || {
            let mut r = Rng::new(7);
            let mut n = 0;
            while !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(r.range(5, 40) as u64));
                let Ok(content) = std::fs::read_to_string(&file) else {
                    continue;
                };
                let k = 5 + r.below(5);
                n += 1;
                let text = format!("obsidian edit {n}");
                let head = format!("## {}", title(k));
                let mut out = vec![];
                let mut lines = content.lines().peekable();
                while let Some(l) = lines.next() {
                    out.push(l.to_string());
                    if l.trim_end() == head {
                        while let Some(nx) = lines.peek() {
                            if nx.starts_with("## ") || nx.starts_with("# ") {
                                break;
                            }
                            lines.next();
                        }
                        out.push(String::new());
                        out.push(text.clone());
                        out.push(String::new());
                    }
                }
                // Written in place, as an editor saves.
                if std::fs::write(&file, out.join("\n") + "\n").is_ok() {
                    last.lock().unwrap().insert(k, text);
                    writes.fetch_add(1, Ordering::Relaxed);
                }
            }
        })
    };
    let count_files = |dir: &Path| {
        std::fs::read_dir(dir)
            .map(|d| {
                d.filter(|e| {
                    e.as_ref()
                        .map(|e| e.file_name().to_string_lossy().contains(".conflict."))
                        .unwrap_or(false)
                })
                .count()
            })
            .unwrap_or(0)
    };
    let files0 = count_files(file.parent().unwrap());
    let copies0 = db.call("vault_info", json!({})).await?["conflict_copies"].clone();
    let mut t = Tally::default();
    let mut r = Rng::new(3);
    let started = Instant::now();
    for i in 0..updates {
        let k = r.below(5);
        update(
            db,
            &mut rev,
            &mut mine,
            k,
            &format!("sideband update {i}"),
            &mut t,
        )
        .await?;
    }
    stop.store(true, Ordering::Relaxed);
    ext.join().unwrap();
    tokio::time::sleep(Duration::from_millis(300)).await;
    let content = std::fs::read_to_string(&file)?;
    let lost_sideband: Vec<usize> = (0..5)
        .filter(|k| section(&content, &title(*k)).as_deref() != mine.get(k).map(|s| s.as_str()))
        .collect();
    let ext_last = ext_last.lock().unwrap().clone();
    let lost_external: Vec<usize> = ext_last
        .iter()
        .filter(|(k, v)| section(&content, &title(**k)).as_deref() != Some(v.as_str()))
        .map(|(k, _)| *k)
        .collect();
    let conflict_copies = std::fs::read_dir(file.parent().unwrap())?
        .filter(|e| {
            e.as_ref()
                .map(|e| e.file_name().to_string_lossy().contains(".conflict."))
                .unwrap_or(false)
        })
        .count();
    println!(
        "phase 1, {:.1} s: Sideband {} updates (p50 {:.1} ms, p95 {:.1} ms), \"Obsidian\" {} writes",
        started.elapsed().as_secs_f64(),
        t.updates,
        crate::pct(&mut t.ms, 0.5),
        crate::pct(&mut t.ms, 0.95),
        ext_writes.load(Ordering::Relaxed)
    );
    println!(
        "  409s {}, re-applied after re-reading {}, entry conflicts {}; copies reported: by successful writes {}, by failed writes {} (new conflict files {})",
        t.conflicts_409,
        t.reapplied,
        t.entry_conflicts,
        t.preserved_copies,
        t.copies_in_errors,
        conflict_copies - files0
    );
    println!(
        "  vault_info.conflict_copies {copies0} -> {}",
        db.call("vault_info", json!({})).await?["conflict_copies"]
    );
    for (m, n) in &t.messages {
        println!("  409 x{n}: {m}");
    }
    println!(
        "  final file: Sideband's last value missing in entries {lost_sideband:?}; \"Obsidian\"'s last value missing in entries {lost_external:?}"
    );

    // Phase 2: the same entry changed outside, then by Sideband from its old revision.
    let n = db.call("read_note", json!({"path": PATH})).await?;
    rev = n["revision"].as_str().unwrap().to_string();
    let content = n["content"].as_str().unwrap().to_string();
    mine.insert(0, section(&content, &title(0)).unwrap());
    let changed = content.replace(
        &format!("## {}\n\n{}", title(0), mine[&0]),
        &format!("## {}\n\nchanged in obsidian", title(0)),
    );
    std::fs::write(&file, changed)?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let mut t2 = Tally::default();
    let ok = update(db, &mut rev, &mut mine, 0, "sideband's change", &mut t2).await?;
    let now = section(&std::fs::read_to_string(&file)?, &title(0));
    println!(
        "phase 2, same entry: Sideband's update {}; the entry now reads {now:?}",
        if ok {
            "APPLIED (overwrote!)"
        } else {
            "refused as an entry conflict"
        }
    );

    // Phase 3: two entries with the same heading.
    let n = db.call("read_note", json!({"path": PATH})).await?;
    let content =
        n["content"].as_str().unwrap().to_string() + "\n## Entry 1\n\nduplicate made in obsidian\n";
    std::fs::write(&file, content)?;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let n = db.call("read_note", json!({"path": PATH})).await?;
    let r = db
        .write(
            "edit_body",
            json!({"path": PATH, "expected_revision": n["revision"],
                   "edits": [{"op": "replace_section", "heading": "## Entry 1", "text": "x"}]}),
        )
        .await;
    println!(
        "phase 3, duplicate heading: {}",
        match r {
            Ok(_) => "edited one of them (ambiguous!)".to_string(),
            Err(e) => format!("refused: {e}"),
        }
    );
    Ok(())
}

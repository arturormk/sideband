//! layout-lab: spike 2 (docs/spikes/02-post-layout.md).
//!
//! `load` writes a deterministic workload into a vault in one of two layouts:
//! - `per-post`: one file per post, metadata in frontmatter (PLAN.md §2.2);
//! - `daily`: one file per channel per day, each post a `##` section, metadata inline.
//!
//! `queries` runs the same questions against either layout and compares the counts with
//! the workload's ground truth. `scratch` tests scratchpad entries under concurrent edits.

mod scratch;
mod workload;

use std::io::Write;
use std::path::PathBuf;
use std::time::Instant;

use anyhow::Context;
use clap::{Parser, Subcommand, ValueEnum};
use serde_json::{Value, json};
use store_lab::vaultdb::{TokenSource, VaultDb};
use workload::{Post, workload};

#[derive(Parser)]
struct Cli {
    #[arg(long, env = "LAYOUT_LAB_URL")]
    url: String,
    /// The vault folder: for the token (`.vaultdb/server.token`) and to measure files on disk.
    #[arg(long, env = "LAYOUT_LAB_VAULT")]
    vault: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Layout {
    PerPost,
    Daily,
}

#[derive(Subcommand)]
enum Cmd {
    /// Publish the workload, one write per post, and record each write's cost.
    Load {
        #[arg(long, value_enum)]
        layout: Layout,
        #[arg(long, default_value_t = 10_000)]
        posts: usize,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        /// One CSV line per post: i, channel, ms, bytes of the file written.
        #[arg(long)]
        csv: PathBuf,
    },
    /// The query suite, with the workload's ground truth.
    Queries {
        #[arg(long, value_enum)]
        layout: Layout,
        #[arg(long, default_value_t = 10_000)]
        posts: usize,
        #[arg(long, default_value_t = 1)]
        seed: u64,
        #[arg(long, default_value_t = 15)]
        runs: usize,
    },
    /// Scratchpad entries: Sideband and an "Obsidian" writer editing one file at once.
    Scratch {
        #[arg(long, default_value_t = 300)]
        updates: usize,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let token = TokenSource::File(cli.vault.join(".vaultdb/server.token"));
    let db = VaultDb::connect(&cli.url, token).await?;
    match cli.cmd {
        Cmd::Load {
            layout,
            posts,
            seed,
            csv,
        } => load(&db, &cli.vault, layout, &workload(posts, seed), &csv).await,
        Cmd::Queries {
            layout,
            posts,
            seed,
            runs,
        } => queries(&db, layout, &workload(posts, seed), runs).await,
        Cmd::Scratch { updates } => scratch::run(&db, &cli.vault, updates).await,
    }
}

fn post_path(p: &Post) -> String {
    format!(
        "Channels/{}/Posts/{}/{}-{:06}-{}.md",
        p.channel,
        p.published.format("%Y-%m"),
        p.published.format("%Y%m%dT%H%M%SZ"),
        p.seq,
        p.author
    )
}

fn day_path(p: &Post) -> String {
    format!(
        "Channels/{}/Posts/{}/{}.md",
        p.channel,
        p.published.format("%Y-%m"),
        p.published.format("%Y-%m-%d")
    )
}

fn stamp(p: &Post) -> String {
    p.published.format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

/// Headings in a body, outside code fences, pushed down two levels so `##` stays the
/// post's own. Returns whether anything changed (the author's Markdown is then altered).
fn demote(body: &str) -> (String, bool) {
    let mut out = vec![];
    let mut fence = false;
    let mut changed = false;
    for line in body.lines() {
        if line.trim_start().starts_with("```") {
            fence = !fence;
        }
        let level = line.bytes().take_while(|&c| c == b'#').count();
        if !fence && (1..=6).contains(&level) && line[level..].starts_with(' ') {
            out.push(format!(
                "{}{}",
                "#".repeat((level + 2).min(6)),
                &line[level..]
            ));
            changed = true;
        } else {
            out.push(line.to_string());
        }
    }
    (out.join("\n"), changed)
}

/// A post as a section of a day file.
fn post_section(p: &Post) -> (String, bool) {
    let (body, changed) = demote(&p.body);
    let reply = p
        .reply_to
        .as_ref()
        .map(|r| format!(" reply_to={r}"))
        .unwrap_or_default();
    let mut s = format!(
        "## {:06} · {} · {}Z\n<!-- sideband id={} seq={} published={}{} -->\n\n**{}**\n\n*Why:* {}\n",
        p.seq,
        p.author,
        p.published.format("%H:%M:%S"),
        p.id,
        p.seq,
        stamp(p),
        reply,
        p.summary,
        p.rationale
    );
    let mut meta = vec![];
    if !p.mentions.is_empty() {
        meta.push(format!(
            "Mentions: {}",
            p.mentions
                .iter()
                .map(|m| format!("[[{m}]]"))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    if !p.tags.is_empty() {
        meta.push(format!(
            "Tags: {}",
            p.tags
                .iter()
                .map(|t| format!("#{t}"))
                .collect::<Vec<_>>()
                .join(" ")
        ));
    }
    if !meta.is_empty() {
        s.push('\n');
        s.push_str(&meta.join(" · "));
        s.push('\n');
    }
    s.push('\n');
    s.push_str(&body);
    s.push('\n');
    (s, changed)
}

fn post_properties(p: &Post) -> Value {
    let mut props = json!({
        "type": "sideband-post", "id": p.id, "channel": p.channel, "seq": p.seq,
        "author": p.author, "published": stamp(p), "summary": p.summary, "rationale": p.rationale,
    });
    if let Some(r) = &p.reply_to {
        props["reply_to"] = json!(r);
    }
    if !p.mentions.is_empty() {
        props["mentions"] = json!(p.mentions);
    }
    if !p.tags.is_empty() {
        props["tags"] = json!(p.tags);
    }
    props
}

fn pct(v: &mut [f64], q: f64) -> f64 {
    v.sort_by(|a, b| a.partial_cmp(b).unwrap());
    if v.is_empty() {
        return 0.0;
    }
    v[((v.len() - 1) as f64 * q).round() as usize]
}

async fn load(
    db: &VaultDb,
    vault: &std::path::Path,
    layout: Layout,
    posts: &[Post],
    csv: &std::path::Path,
) -> anyhow::Result<()> {
    let mut out = std::fs::File::create(csv)?;
    writeln!(out, "i,channel,ms,file_bytes,new_file")?;
    for p in workload::PARTICIPANTS {
        let r = db
            .write(
                "create_note",
                json!({"path": format!("Participants/{p}.md"),
                       "properties": {"type": "sideband-participant", "name": p},
                       "body": format!("# {p}\n")}),
            )
            .await;
        if let Err(e) = r
            && e.kind() != "conflict"
        {
            return Err(e.into());
        }
    }
    let mut revs: std::collections::HashMap<String, String> = Default::default();
    let (mut block, mut all) = (vec![], vec![]);
    let (mut written, mut files, mut demoted, mut conflicts) = (0u64, 0u64, 0u64, 0u64);
    let t_all = Instant::now();
    for (i, p) in posts.iter().enumerate() {
        let t = Instant::now();
        let (path, new_file) = match layout {
            Layout::PerPost => {
                let path = post_path(p);
                db.write(
                    "create_note",
                    json!({"path": path, "properties": post_properties(p),
                           "body": format!("{}\n", p.body)}),
                )
                .await
                .with_context(|| path.clone())?;
                (path, true)
            }
            Layout::Daily => {
                let path = day_path(p);
                let (section, changed) = post_section(p);
                demoted += changed as u64;
                let new_file = !revs.contains_key(&path);
                let res = if new_file {
                    db.write(
                        "create_note",
                        json!({"path": path,
                               "properties": {"type": "sideband-day", "channel": p.channel,
                                              "date": p.published.format("%Y-%m-%d").to_string()},
                               "body": section}),
                    )
                    .await
                } else {
                    let mut r = Err(store_lab::vaultdb::Error::Transport("unreachable".into()));
                    for _ in 0..3 {
                        r = db
                            .write(
                                "edit_body",
                                json!({"path": path, "expected_revision": revs[&path],
                                       "edits": [{"op": "append", "text": format!("\n{section}")}]}),
                            )
                            .await;
                        match &r {
                            Err(e) if e.kind() == "conflict" => {
                                conflicts += 1;
                                let n = db.call("read_note", json!({"path": path})).await?;
                                revs.insert(path.clone(), n["revision"].as_str().unwrap().into());
                            }
                            _ => break,
                        }
                    }
                    r
                };
                let res = res.with_context(|| path.clone())?;
                revs.insert(path.clone(), res["revision"].as_str().unwrap().into());
                (path, new_file)
            }
        };
        let ms = t.elapsed().as_secs_f64() * 1e3;
        let size = std::fs::metadata(vault.join(&path))?.len();
        written += size;
        files += new_file as u64;
        writeln!(out, "{i},{},{ms:.2},{size},{}", p.channel, new_file as u8)?;
        block.push(ms);
        all.push(ms);
        if (i + 1) % 1000 == 0 {
            eprintln!(
                "{:>6} posts: last 1000 p50 {:.1} ms p95 {:.1} ms; {:.0} s so far",
                i + 1,
                pct(&mut block, 0.5),
                pct(&mut block, 0.95),
                t_all.elapsed().as_secs_f64()
            );
            block.clear();
        }
    }
    let n = posts.len() as f64;
    println!(
        "{} posts in {:.0} s: p50 {:.1} ms, p95 {:.1} ms, max {:.1} ms",
        posts.len(),
        t_all.elapsed().as_secs_f64(),
        pct(&mut all, 0.5),
        pct(&mut all, 0.95),
        pct(&mut all, 1.0)
    );
    println!(
        "files created {files}; writes to existing files {}; bytes written {:.1} MB ({:.0} B per post)",
        posts.len() as u64 - files,
        written as f64 / 1e6,
        written as f64 / n
    );
    if layout == Layout::Daily {
        println!("bodies with headings demoted {demoted}; append conflicts {conflicts}");
    }
    Ok(())
}

struct Q {
    name: &'static str,
    truth: usize,
}

async fn time<F, Fut>(runs: usize, mut f: F) -> anyhow::Result<(usize, f64)>
where
    F: FnMut() -> Fut,
    Fut: std::future::Future<Output = anyhow::Result<usize>>,
{
    let n = f().await?; // warm
    let mut ms = vec![];
    for _ in 0..runs {
        let t = Instant::now();
        f().await?;
        ms.push(t.elapsed().as_secs_f64() * 1e3);
    }
    Ok((n, pct(&mut ms, 0.5)))
}

fn count(v: &Value) -> usize {
    v["rows"][0][0].as_u64().unwrap_or(0) as usize
}

fn has_word(text: &str, w: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric())
        .any(|x| x.eq_ignore_ascii_case(w))
}

/// Posts of a day file, as `(path, line_start, line_end)`.
const DAILY_POSTS: &str = "WITH p AS (
    SELECT s.path, s.line_start,
           COALESCE(LEAD(s.line_start) OVER (PARTITION BY s.path ORDER BY s.line_start) - 1,
                    1000000000) AS line_end
    FROM sections s JOIN documents d ON d.path = s.path
    WHERE d.type = 'sideband-day' AND s.level = 2)";

async fn queries(db: &VaultDb, layout: Layout, posts: &[Post], runs: usize) -> anyhow::Result<()> {
    let ch = "general";
    let who = "ana";
    let tag = "release";
    let author = "agent-ops";
    let (w1, w2) = ("fsync", "recovery");
    let mut replies: std::collections::HashMap<&str, usize> = Default::default();
    for p in posts {
        if let Some(r) = &p.reply_to {
            *replies.entry(r.as_str()).or_default() += 1;
        }
    }
    let (parent, n_replies) = replies.iter().max_by_key(|e| (*e.1, *e.0)).unwrap();
    let target = &posts[posts.len() / 2];
    let in_ch: Vec<&Post> = posts.iter().filter(|p| p.channel == ch).collect();
    let since = in_ch.len() as u64 - 50;
    let text = |p: &Post| format!("{} {} {}", p.summary, p.rationale, p.body);
    let truth = [
        Q {
            name: "timeline: latest 50 in a channel, with content",
            truth: 50,
        },
        Q {
            name: "since seq N in a channel",
            truth: 50,
        },
        Q {
            name: "mentions of a participant",
            truth: posts
                .iter()
                .filter(|p| p.mentions.iter().any(|m| m == who))
                .count(),
        },
        Q {
            name: "tagged",
            truth: posts
                .iter()
                .filter(|p| p.tags.iter().any(|t| t == tag))
                .count(),
        },
        Q {
            name: "replies to a post",
            truth: *n_replies,
        },
        Q {
            name: "post by id, with content",
            truth: 1,
        },
        Q {
            name: "posts by an author in a channel",
            truth: in_ch.iter().filter(|p| p.author == author).count(),
        },
        Q {
            name: "search two words in a channel (posts)",
            truth: in_ch
                .iter()
                .filter(|p| has_word(&text(p), w1) && has_word(&text(p), w2))
                .count(),
        },
    ];
    let mut results = vec![];
    match layout {
        Layout::PerPost => {
            results.push(time(runs, || async {
                let r = db.query("SELECT path FROM documents WHERE type = 'sideband-post' AND channel = ? ORDER BY seq DESC LIMIT 50", json!([ch])).await?;
                let paths: Vec<Value> = r["rows"].as_array().unwrap().iter().map(|x| x[0].clone()).collect();
                let mut n = 0;
                for c in paths.chunks(20) {
                    n += db.call("read_notes", json!({"paths": c})).await?["notes"].as_array().unwrap().len();
                }
                Ok(n)
            }).await?);
            results.push(time(runs, || async {
                let r = db.query("SELECT path FROM documents WHERE type = 'sideband-post' AND channel = ? AND seq > ? ORDER BY seq", json!([ch, since])).await?;
                Ok(r["rows"].as_array().unwrap().len())
            }).await?);
            results.push(time(runs, || async { Ok(count(&db.query("SELECT count(*) FROM documents WHERE type = 'sideband-post' AND contains(mentions, ?)", json!([who])).await?)) }).await?);
            results.push(time(runs, || async { Ok(count(&db.query("SELECT count(*) FROM documents WHERE type = 'sideband-post' AND contains(tags, ?)", json!([tag])).await?)) }).await?);
            results.push(time(runs, || async { Ok(count(&db.query("SELECT count(*) FROM documents WHERE type = 'sideband-post' AND reply_to = ?", json!([parent])).await?)) }).await?);
            results.push(
                time(runs, || async {
                    let r = db
                        .query(
                            "SELECT path FROM documents WHERE id = ?",
                            json!([target.id]),
                        )
                        .await?;
                    let path = r["rows"][0][0].clone();
                    db.call("read_note", json!({"path": path})).await?;
                    Ok(r["rows"].as_array().unwrap().len())
                })
                .await?,
            );
            results.push(time(runs, || async { Ok(count(&db.query("SELECT count(*) FROM documents WHERE type = 'sideband-post' AND channel = ? AND author = ?", json!([ch, author])).await?)) }).await?);
            results.push(time(runs, || async {
                let r = db.call("search", json!({"query": format!("{w1} {w2}"), "where": "type = 'sideband-post' AND channel = ?", "params": [ch], "limit": 1000})).await?;
                Ok(r["hits"].as_array().unwrap().len())
            }).await?);
        }
        Layout::Daily => {
            results.push(time(runs, || async {
                let r = db.query("SELECT s.path, s.line_start FROM sections s JOIN documents d ON d.path = s.path WHERE d.type = 'sideband-day' AND d.channel = ? AND s.level = 2 ORDER BY d.date DESC, s.line_start DESC LIMIT 50", json!([ch])).await?;
                let rows = r["rows"].as_array().unwrap();
                let mut paths: Vec<Value> = vec![];
                for x in rows {
                    if !paths.contains(&x[0]) {
                        paths.push(x[0].clone());
                    }
                }
                // The posts' text is then cut out of the day files by line.
                for c in paths.chunks(20) {
                    db.call("read_notes", json!({"paths": c})).await?;
                }
                Ok(rows.len())
            }).await?);
            results.push(time(runs, || async {
                let r = db.query("SELECT s.path FROM sections s JOIN documents d ON d.path = s.path WHERE d.type = 'sideband-day' AND d.channel = ? AND s.level = 2 AND s.heading >= ? ORDER BY s.heading", json!([ch, format!("{:06}", since + 1)])).await?;
                Ok(r["rows"].as_array().unwrap().len())
            }).await?);
            results.push(time(runs, || async { Ok(count(&db.query(&format!("{DAILY_POSTS} SELECT count(DISTINCT p.path || ':' || p.line_start) FROM p JOIN links l ON l.path = p.path AND l.line BETWEEN p.line_start AND p.line_end WHERE l.target = ?"), json!([who])).await?)) }).await?);
            results.push(time(runs, || async { Ok(count(&db.query(&format!("{DAILY_POSTS} SELECT count(DISTINCT p.path || ':' || p.line_start) FROM p JOIN tags t ON t.path = p.path AND t.line BETWEEN p.line_start AND p.line_end WHERE t.tag = ?"), json!([tag])).await?)) }).await?);
            results.push(time(runs, || async {
                let r = db.call("grep", json!({"pattern": format!("reply_to={parent}"), "where": "type = 'sideband-day'", "limit": 1000, "context": 0})).await?;
                Ok(r["matches"].as_u64().unwrap() as usize)
            }).await?);
            results.push(time(runs, || async {
                let r = db.call("grep", json!({"pattern": format!("id={} ", target.id), "where": "type = 'sideband-day'", "limit": 10, "context": 0})).await?;
                let path = r["hits"][0]["path"].clone();
                db.call("read_note", json!({"path": path})).await?;
                Ok(r["matches"].as_u64().unwrap() as usize)
            }).await?);
            results.push(time(runs, || async { Ok(count(&db.query("SELECT count(*) FROM sections s JOIN documents d ON d.path = s.path WHERE d.type = 'sideband-day' AND d.channel = ? AND s.level = 2 AND s.heading LIKE ?", json!([ch, format!("% · {author} · %")])).await?)) }).await?);
            results.push(time(runs, || async {
                // A hit is a day file; its `heading` is only the best section in it.
                let r = db.call("search", json!({"query": format!("{w1} {w2}"), "where": "type = 'sideband-day' AND channel = ?", "params": [ch], "limit": 1000})).await?;
                Ok(r["hits"].as_array().unwrap().len())
            }).await?);
        }
    }
    println!(
        "{:<46} {:>7} {:>7} {:>9}",
        "query", "truth", "got", "median"
    );
    for (q, (n, ms)) in truth.iter().zip(results) {
        println!("{:<46} {:>7} {:>7} {:>6.1} ms", q.name, q.truth, n, ms);
    }
    Ok(())
}

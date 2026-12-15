//! store-lab: spike 1, the VaultDB server as Sideband's store (docs/spikes/01-vaultdb-server-store.md).

use store_lab::{follow, publish, state, vaultdb};

use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Context;
use clap::{Parser, Subcommand};
use serde_json::json;

use publish::{CrashAt, PostInput, Sideband};
use state::State;
use vaultdb::{TokenSource, VaultDb};

#[derive(Parser)]
struct Cli {
    /// VaultDB's URL (PLAN.md §2.4).
    #[arg(long, default_value = "http://127.0.0.1:8765", env = "STORE_LAB_URL")]
    url: String,
    /// The vault's token file.
    #[arg(long, env = "STORE_LAB_TOKEN_FILE", conflicts_with = "token_cmd")]
    token_file: Option<PathBuf>,
    /// A command that prints the token.
    #[arg(long, env = "STORE_LAB_TOKEN_CMD")]
    token_cmd: Option<String>,
    /// Sideband's own state database (never inside the vault).
    #[arg(long, default_value = "store-lab.sqlite", env = "STORE_LAB_STATE")]
    state: PathBuf,
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// VaultDB version and vault overview.
    Info,
    /// Publish one post.
    Post {
        #[arg(long)]
        channel: String,
        #[arg(long)]
        author: String,
        #[arg(long)]
        rationale: Option<String>,
        #[arg(long)]
        summary: Option<String>,
        #[arg(long, default_value = "")]
        body: String,
        /// A Markdown attachment (its file name is kept). Repeatable.
        #[arg(long)]
        md: Vec<PathBuf>,
        /// A binary attachment, uploaded with PUT /files. Repeatable.
        #[arg(long)]
        file: Vec<PathBuf>,
        #[arg(long, value_enum)]
        crash_at: Option<CrashAt>,
    },
    /// Startup recovery: settle pending seqs and in-flight writes.
    Reconcile,
    /// Check the sequence log against the vault (via query with params).
    Check,
    /// Follow `changes`, printing one JSON line per change.
    Follow {
        #[arg(long, default_value_t = 30)]
        secs: u64,
        #[arg(long, default_value_t = 10.0)]
        wait: f64,
    },
    /// Sequential publish latency.
    BenchLatency {
        #[arg(long, default_value_t = 200)]
        n: usize,
        #[arg(long, default_value = "bench-latency")]
        channel: String,
        /// Size of one Markdown attachment per post, 0 for none.
        #[arg(long, default_value_t = 0)]
        md_bytes: usize,
        #[arg(long, default_value_t = 2000)]
        body_bytes: usize,
    },
    /// Concurrent posters over one or more channels; then verify order and contiguity.
    BenchConcurrent {
        #[arg(long, default_value_t = 8)]
        posters: usize,
        #[arg(long, default_value_t = 50)]
        posts: usize,
        #[arg(long, default_value_t = 1)]
        channels: usize,
    },
    /// Upload a large file while posting to another channel; report how posts are delayed.
    UploadDelay {
        #[arg(long)]
        file: PathBuf,
        #[arg(long, default_value_t = 0.5)]
        every: f64,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    let cli = Cli::parse();
    let source = match (&cli.token_file, &cli.token_cmd) {
        (Some(f), _) => TokenSource::File(f.clone()),
        (None, Some(c)) => TokenSource::Command(c.clone()),
        _ => anyhow::bail!("give --token-file or --token-cmd"),
    };
    let db = VaultDb::connect(&cli.url, source)
        .await
        .context("connecting to VaultDB")?;
    let st = State::open(&cli.state)?;
    let mut sb = Sideband::new(db, st);

    match cli.cmd {
        Cmd::Info => {
            let v = sb.db.call("vault_info", json!({})).await?;
            println!(
                "vaultdb {} · notes {} · files {}",
                sb.db.version, v["notes"], v["files"]
            );
        }
        Cmd::Post {
            channel,
            author,
            rationale,
            summary,
            body,
            md,
            file,
            crash_at,
        } => {
            sb.crash_at = crash_at;
            let rep = sb.reconcile().await?;
            rep.iter().for_each(|l| eprintln!("reconcile: {l}"));
            let d = sb.new_draft(&channel, &author)?;
            for f in &file {
                let a = sb.attach_binary(&d, f).await?;
                eprintln!("attached {} {}", a.path, a.revision.unwrap_or_default());
            }
            for m in &md {
                let name = m.file_name().and_then(|n| n.to_str()).context("md name")?;
                sb.attach_markdown(&d, name, &std::fs::read_to_string(m)?)?;
            }
            let p = sb
                .publish(
                    &d,
                    &PostInput {
                        rationale,
                        summary,
                        body,
                        ..Default::default()
                    },
                )
                .await?;
            println!(
                "{}",
                json!({"channel": p.channel, "seq": p.seq, "id": p.id, "path": p.path,
                "revision": p.revision, "warning": p.warning, "batch_ms": ms(p.t_batch)})
            );
        }
        Cmd::Reconcile => {
            let rep = sb.reconcile().await?;
            if rep.is_empty() {
                println!("nothing to reconcile");
            }
            rep.iter().for_each(|l| println!("{l}"));
        }
        Cmd::Check => check(&sb).await?,
        Cmd::Follow { secs, wait } => {
            let t0 = Instant::now();
            follow::follow(&sb, Duration::from_secs(secs), wait, |e| {
                let mut j = e.json;
                j["t_ms"] = json!(e.at.duration_since(t0).as_millis() as u64);
                println!("{j}");
            })
            .await?;
        }
        Cmd::BenchLatency {
            n,
            channel,
            md_bytes,
            body_bytes,
        } => {
            sb.reconcile().await?;
            let body = "lorem ipsum ".repeat(body_bytes / 12);
            let md = "# Results\n\n".to_string() + &"- a finding\n".repeat(md_bytes / 12);
            let mut total = vec![];
            let mut batch = vec![];
            let mut alloc = vec![];
            let mut mark = vec![];
            for i in 0..n {
                let t = Instant::now();
                let d = sb.new_draft(&channel, "bench")?;
                if md_bytes > 0 {
                    sb.attach_markdown(&d, "RESULTS.md", &md)?;
                }
                let p = sb.publish(&d, &input(i, &body)).await?;
                total.push(t.elapsed());
                batch.push(p.t_batch);
                alloc.push(p.t_alloc);
                mark.push(p.t_mark);
                if let Some(w) = p.warning {
                    eprintln!("warning: {w}");
                }
            }
            println!("sequential publish, n={n}, body {body_bytes} B, md attachment {md_bytes} B");
            println!("  total  {}", stats(&mut total));
            println!("  batch  {}", stats(&mut batch));
            println!("  alloc  {}", stats(&mut alloc));
            println!("  mark   {}", stats(&mut mark));
        }
        Cmd::BenchConcurrent {
            posters,
            posts,
            channels,
        } => {
            sb.reconcile().await?;
            let sb = Arc::new(sb);
            let t = Instant::now();
            let mut handles = vec![];
            for k in 0..posters {
                let sb = sb.clone();
                handles.push(tokio::spawn(async move {
                    let mut lat = vec![];
                    let mut lock = vec![];
                    let mut errs = vec![];
                    for i in 0..posts {
                        let ch = format!("bench-conc-{}", (k + i) % channels);
                        let t = Instant::now();
                        let r = async {
                            let d = sb.new_draft(&ch, &format!("poster{k}"))?;
                            sb.publish(&d, &input(i, "concurrent body")).await
                        }
                        .await;
                        match r {
                            Ok(p) => {
                                lat.push(t.elapsed());
                                lock.push(p.t_lock);
                            }
                            Err(e) => errs.push(format!("{e:#}")),
                        }
                    }
                    (lat, lock, errs)
                }));
            }
            let (mut lat, mut lock, mut errs) = (vec![], vec![], vec![]);
            for h in handles {
                let (l, w, e) = h.await?;
                lat.extend(l);
                lock.extend(w);
                errs.extend(e);
            }
            let wall = t.elapsed();
            println!(
                "concurrent: {posters} posters × {posts} posts over {channels} channel(s): {} ok, {} errors, {:.1} posts/s, {} busy retries",
                lat.len(),
                errs.len(),
                lat.len() as f64 / wall.as_secs_f64(),
                sb.db
                    .busy_retries
                    .load(std::sync::atomic::Ordering::Relaxed)
            );
            println!("  latency     {}", stats(&mut lat));
            println!("  lock wait   {}", stats(&mut lock));
            errs.iter().take(5).for_each(|e| println!("  error: {e}"));
            check(&sb).await?;
        }
        Cmd::UploadDelay { file, every } => {
            sb.reconcile().await?;
            let sb = Arc::new(sb);
            let size = std::fs::metadata(&file)?.len();
            let t0 = Instant::now();
            let up = {
                let sb = sb.clone();
                tokio::spawn(async move {
                    let d = sb.new_draft("bench-upload", "uploader")?;
                    let r = sb.attach_binary(&d, &file).await;
                    anyhow::Ok((t0.elapsed(), r.map(|f| f.revision)))
                })
            };
            let mut samples = vec![];
            while !up.is_finished() || samples.len() < 3 {
                let t = Instant::now();
                let d = sb.new_draft("bench-during", "poster")?;
                let p = sb
                    .publish(&d, &input(samples.len(), "during upload"))
                    .await?;
                samples.push((t.duration_since(t0), t.elapsed(), p.t_batch));
                tokio::time::sleep(Duration::from_secs_f64(every)).await;
                if up.is_finished() && samples.len() > 3 {
                    break;
                }
            }
            let (done, r) = up.await??;
            println!(
                "upload {} MB: {:.1} s, result {:?}",
                size >> 20,
                done.as_secs_f64(),
                r.map_err(|e| format!("{e:#}"))
            );
            println!("posts to another channel meanwhile (start s → publish ms, batch ms):");
            for (at, lat, b) in &samples {
                let mark = if *at > done { " (after upload)" } else { "" };
                println!(
                    "  {:6.2} s → {:6.1} ms, batch {:6.1} ms{mark}",
                    at.as_secs_f64(),
                    ms(*lat),
                    ms(*b)
                );
            }
        }
    }
    Ok(())
}

fn input(i: usize, body: &str) -> PostInput {
    PostInput {
        rationale: Some(format!("benchmark post {i}")),
        summary: Some(format!("summary of benchmark post {i}")),
        body: body.to_string(),
        tags: vec!["bench".into()],
        ..Default::default()
    }
}

/// The sequence log must match the vault: seqs 1..N contiguous, each file there with the
/// same id, seq and revision. Queried through VaultDB with params, as Sideband will.
async fn check(sb: &Sideband) -> anyhow::Result<()> {
    for ch in sb.st.channels()? {
        let log = sb.st.published(&ch)?;
        let contiguous = log
            .iter()
            .enumerate()
            .all(|(i, (s, _, _))| *s == i as i64 + 1);
        let mut vault = vec![];
        let mut after = 0i64;
        loop {
            let r = sb.db.query(
                "SELECT path, seq, revision FROM documents WHERE type = 'sideband-post' AND channel = :channel \
                 AND as_number(seq) > :after ORDER BY seq LIMIT 1000",
                json!({"channel": ch, "after": after}),
            ).await?;
            let rows = r["rows"].as_array().cloned().unwrap_or_default();
            if rows.is_empty() {
                break;
            }
            for row in &rows {
                let seq: i64 = row[1]
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .or(row[1].as_i64())
                    .unwrap_or(-1);
                vault.push((
                    seq,
                    row[0].as_str().unwrap_or("").to_string(),
                    row[2].as_str().unwrap_or("").to_string(),
                ));
                after = seq;
            }
            if rows.len() < 1000 {
                break;
            }
        }
        let same = log.len() == vault.len()
            && log
                .iter()
                .zip(&vault)
                .all(|(a, b)| a.0 == b.0 && a.1 == b.1 && a.2 == b.2);
        println!(
            "check {ch}: log {} posts, contiguous {contiguous}; vault {} posts; log == vault: {same}",
            log.len(),
            vault.len()
        );
        if !same {
            let diff: Vec<_> = log
                .iter()
                .zip(&vault)
                .filter(|(a, b)| a != b)
                .take(3)
                .collect();
            println!("  first differences: {diff:?}");
        }
    }
    Ok(())
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn stats(v: &mut [Duration]) -> String {
    if v.is_empty() {
        return "no samples".into();
    }
    v.sort();
    let p = |q: f64| ms(v[((v.len() - 1) as f64 * q).round() as usize]);
    format!(
        "p50 {:.1} ms · p95 {:.1} ms · max {:.1} ms (n={})",
        p(0.5),
        p(0.95),
        p(1.0),
        v.len()
    )
}

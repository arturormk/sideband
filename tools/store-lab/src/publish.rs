//! The publish sequence of PLAN.md §2.1, against the VaultDB JSON API.
//!
//! draft → binary attachments (PUT /files, never replacing) → publish:
//! channel lock → allocate seq (pending) → one `batch` of create_note
//! (Markdown attachments + the post) = commit point → mark published.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Context, anyhow, bail};
use serde_json::{Value, json};
use tokio::sync::Mutex as AsyncMutex;

use crate::state::{DraftFile, State};
use crate::vaultdb::VaultDb;

/// Where to stop the process on purpose, to test recovery.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum CrashAt {
    /// After the seq is allocated (pending), before anything is written to the vault.
    AfterAlloc,
    /// After the batch is on disk, before the seq is marked published.
    AfterBatch,
}

#[derive(Debug, Default, Clone)]
pub struct PostInput {
    pub rationale: Option<String>,
    pub summary: Option<String>,
    pub body: String,
    pub reply_to: Option<String>,
    pub tags: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct Published {
    pub channel: String,
    pub seq: i64,
    pub id: String,
    pub path: String,
    pub revision: String,
    pub warning: Option<String>,
    /// Time waiting for the channel lock, allocating, in the batch, marking.
    pub t_lock: Duration,
    pub t_alloc: Duration,
    pub t_batch: Duration,
    pub t_mark: Duration,
}

pub struct Sideband {
    pub db: VaultDb,
    pub st: State,
    locks: std::sync::Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    pub crash_at: Option<CrashAt>,
}

/// Usernames, channel names and file names become path components: check their form
/// (PLAN.md §2.3). This is about paths, not trust.
pub fn check_name(what: &str, s: &str) -> anyhow::Result<()> {
    let ok = !s.is_empty()
        && s.len() <= 64
        && s.chars().next().is_some_and(|c| c.is_ascii_alphanumeric())
        && s.chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-'))
        && !s.contains("..");
    if !ok {
        bail!(
            "invalid {what} {s:?}: letters, digits, '.', '_', '-'; must start with a letter or digit; at most 64"
        );
    }
    Ok(())
}

fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub fn channel_dir(channel: &str) -> String {
    format!("Channels/{channel}")
}

impl Sideband {
    pub fn new(db: VaultDb, st: State) -> Self {
        Sideband {
            db,
            st,
            locks: Default::default(),
            crash_at: None,
        }
    }

    fn lock_for(&self, channel: &str) -> Arc<AsyncMutex<()>> {
        self.locks
            .lock()
            .unwrap()
            .entry(channel.to_string())
            .or_default()
            .clone()
    }

    pub fn new_draft(&self, channel: &str, author: &str) -> anyhow::Result<String> {
        check_name("channel", channel)?;
        check_name("username", author)?;
        let id = ulid::Ulid::new().to_string();
        self.st.new_draft(&id, channel, author, &now())?;
        Ok(id)
    }

    fn doc_path(&self, channel: &str, draft: &str, name: &str) -> String {
        format!("{}/Documents/{draft}/{name}", channel_dir(channel))
    }

    /// Upload a binary attachment now, into the draft's folder (never replacing).
    pub async fn attach_binary(&self, draft: &str, src: &Path) -> anyhow::Result<DraftFile> {
        let (channel, _, status) = self.st.draft(draft)?;
        if status != "open" {
            bail!("draft {draft} is {status}");
        }
        let name = src
            .file_name()
            .and_then(|n| n.to_str())
            .context("file name")?
            .to_string();
        check_name("file name", &name)?;
        if name.ends_with(".md") {
            bail!("Markdown attachments go through attach_markdown");
        }
        let path = self.doc_path(&channel, draft, &name);
        self.st.write_in_flight(&path, &now())?;
        match self.db.put_new_file(&path, src).await {
            Ok(v) => {
                let rev = v["revision"]
                    .as_str()
                    .context("PUT result without revision")?
                    .to_string();
                self.st.write_done(&path, &rev)?;
                let f = DraftFile {
                    name,
                    kind: "binary".into(),
                    path,
                    revision: Some(rev),
                    content: None,
                };
                self.st.add_draft_file(draft, &f)?;
                Ok(f)
            }
            Err(e) => {
                if e.definitely_not_applied() {
                    self.st.write_abandoned(&path)?;
                }
                Err(e.into())
            }
        }
    }

    /// Markdown attachments stay in the draft until the post is published (PLAN.md §2.1).
    pub fn attach_markdown(&self, draft: &str, name: &str, content: &str) -> anyhow::Result<()> {
        let (channel, _, _) = self.st.draft(draft)?;
        check_name("file name", name)?;
        if !name.ends_with(".md") {
            bail!("{name}: Markdown attachments end in .md");
        }
        let path = self.doc_path(&channel, draft, name);
        self.st.add_draft_file(
            draft,
            &DraftFile {
                name: name.into(),
                kind: "markdown".into(),
                path,
                revision: None,
                content: Some(content.into()),
            },
        )
    }

    pub async fn publish(&self, draft: &str, input: &PostInput) -> anyhow::Result<Published> {
        let (channel, author, status) = self.st.draft(draft)?;
        if status != "open" {
            bail!("draft {draft} is {status}");
        }
        let files = self.st.draft_files(draft)?;

        let t0 = Instant::now();
        let lock = self.lock_for(&channel);
        let _guard = lock.lock().await;
        let t_lock = t0.elapsed();

        // An earlier publish in this channel had an unknown outcome: settle it first, or
        // refuse (VaultDB unreachable) without allocating, so seqs stay gapless.
        for p in self
            .st
            .pending()?
            .into_iter()
            .filter(|p| p.channel == channel)
            .rev()
        {
            let r = self
                .settle(&p)
                .await
                .context("an earlier post in this channel is unsettled")?;
            eprintln!("settled before publishing: {r}");
        }

        let t1 = Instant::now();
        let ts = chrono::Utc::now();
        let stamp = ts.format("%Y%m%dT%H%M%SZ").to_string();
        let month = ts.format("%Y-%m").to_string();
        let published_at = ts.format("%Y-%m-%dT%H:%M:%SZ").to_string();
        let (seq, path) = self.st.alloc_seq(&channel, draft, |seq| {
            format!(
                "{}/Posts/{month}/{stamp}-{seq:06}-{author}.md",
                channel_dir(&channel)
            )
        })?;
        let t_alloc = t1.elapsed();
        if self.crash_at == Some(CrashAt::AfterAlloc) {
            eprintln!("crash-at after-alloc: {channel} seq {seq} pending, nothing written");
            std::process::exit(86);
        }

        // The post: frontmatter for triage, body = long form (PLAN.md §2.2).
        let mut props = json!({
            "type": "sideband-post",
            "id": draft,
            "channel": channel,
            "seq": seq,
            "author": author,
            "published": published_at,
        });
        if let Some(r) = &input.rationale {
            props["rationale"] = json!(r);
        }
        if let Some(s) = &input.summary {
            props["summary"] = json!(s);
        }
        if let Some(r) = &input.reply_to {
            props["reply_to"] = json!(r);
        }
        if !input.tags.is_empty() {
            props["tags"] = json!(input.tags);
        }
        if !files.is_empty() {
            props["attachments"] = json!(
                files
                    .iter()
                    .map(|f| format!("[[{}]]", f.path))
                    .collect::<Vec<_>>()
            );
        }

        let mut steps: Vec<Value> = files
            .iter()
            .filter(|f| f.kind == "markdown")
            .map(|f| json!({ "op": "create_note", "path": f.path, "body": f.content }))
            .collect();
        let mut body = input.body.clone();
        if !body.is_empty() && !body.ends_with('\n') {
            body.push('\n');
        }
        steps.push(json!({ "op": "create_note", "path": path, "properties": props, "body": body }));
        let paths: Vec<String> = steps
            .iter()
            .map(|s| s["path"].as_str().unwrap().to_string())
            .collect();
        for p in &paths {
            self.st.write_in_flight(p, &now())?;
        }

        let t2 = Instant::now();
        let res = self.db.write("batch", json!({ "steps": steps })).await;
        let t_batch = t2.elapsed();
        let res = match res {
            Ok(v) => v,
            Err(e) if e.definitely_not_applied() => {
                // Nothing was written (C14): give the seq back; no gap.
                for p in &paths {
                    self.st.write_abandoned(p)?;
                }
                self.st.release_seq(&channel, seq)?;
                return Err(anyhow!(e).context(format!(
                    "publish {channel}: nothing written, seq {seq} released"
                )));
            }
            Err(e) => {
                // Unknown outcome: leave it pending; reconcile decides from the vault.
                return Err(anyhow!(e).context(format!(
                    "publish {channel} seq {seq}: outcome unknown, left pending"
                )));
            }
        };
        let mut post_rev = None;
        for f in res["files"]
            .as_array()
            .context("batch result without files")?
        {
            let (p, r) = (
                f["path"].as_str().unwrap_or(""),
                f["revision"].as_str().unwrap_or(""),
            );
            self.st.write_done(p, r)?;
            if p == path {
                post_rev = Some(r.to_string());
            }
        }
        let post_rev = post_rev.context("batch result lacks the post")?;
        if self.crash_at == Some(CrashAt::AfterBatch) {
            eprintln!("crash-at after-batch: {channel} seq {seq} on disk, still pending");
            std::process::exit(87);
        }

        let t3 = Instant::now();
        self.st
            .mark_published(&channel, seq, &post_rev, &published_at, Some(draft))?;
        let t_mark = t3.elapsed();
        let warning = res["warning"].as_str().map(String::from);
        Ok(Published {
            channel,
            seq,
            id: draft.into(),
            path,
            revision: post_rev,
            warning,
            t_lock,
            t_alloc,
            t_batch,
            t_mark,
        })
    }

    /// Settle one pending seq from what is on disk. A pending seq is always the last of
    /// its channel when this runs (startup, or under the channel lock before allocating),
    /// so releasing it leaves no gap.
    async fn settle(&self, p: &crate::state::Pending) -> anyhow::Result<String> {
        match self.db.call("read_note", json!({ "path": p.path })).await {
            Ok(note) => {
                if note["properties"]["id"].as_str() != Some(p.id.as_str()) {
                    bail!(
                        "{}: exists but is not post {}; refusing to guess",
                        p.path,
                        p.id
                    );
                }
                let rev = note["revision"].as_str().unwrap_or("").to_string();
                self.st.write_done(&p.path, &rev)?;
                let at = note["properties"]["published"]
                    .as_str()
                    .unwrap_or("")
                    .to_string();
                self.st
                    .mark_published(&p.channel, p.seq, &rev, &at, Some(&p.id))?;
                Ok(format!(
                    "{} seq {}: post on disk → published",
                    p.channel, p.seq
                ))
            }
            Err(e) if e.kind() == "not_found" => {
                self.st.write_abandoned(&p.path)?;
                self.st.release_seq(&p.channel, p.seq)?;
                Ok(format!(
                    "{} seq {}: no post on disk → released (no gap)",
                    p.channel, p.seq
                ))
            }
            Err(e) => Err(anyhow!(e).context(format!("cannot settle {} seq {}", p.channel, p.seq))),
        }
    }

    /// Startup recovery (PLAN.md §2.1). Runs before publishing is accepted.
    pub async fn reconcile(&self) -> anyhow::Result<Vec<String>> {
        let mut report = vec![];
        // Highest seq first: each is then the last of its channel when settled.
        let mut pending = self.st.pending()?;
        pending.sort_by(|a, b| (&a.channel, b.seq).cmp(&(&b.channel, a.seq)));
        for p in &pending {
            report.push(self.settle(p).await?);
        }
        // In-flight writes left by a crash: find out whether they reached the disk.
        for path in self.st.in_flight_writes()? {
            match self.db.call("read_note", json!({ "path": path })).await {
                Ok(n) => {
                    self.st
                        .write_done(&path, n["revision"].as_str().unwrap_or(""))?;
                    report.push(format!("{path}: in-flight write found on disk → own"));
                }
                Err(e) if e.kind() == "not_found" => {
                    self.st.write_abandoned(&path)?;
                    report.push(format!("{path}: in-flight write not on disk → forgotten"));
                }
                Err(e) => return Err(e.into()),
            }
        }
        Ok(report)
    }
}

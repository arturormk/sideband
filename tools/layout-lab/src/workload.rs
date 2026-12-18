//! A deterministic workload: the same seed gives the same posts, so both layouts get
//! identical content and the query suite can derive its parameters from it.

use chrono::{DateTime, Duration, TimeZone, Utc};

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Rng {
        Rng(seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1)
    }
    pub fn next(&mut self) -> u64 {
        // xorshift64*
        let mut x = self.0;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.0 = x;
        x.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
    pub fn range(&mut self, lo: usize, hi: usize) -> usize {
        lo + self.below(hi - lo + 1)
    }
    pub fn chance(&mut self, p: f64) -> bool {
        ((self.next() >> 11) as f64 / (1u64 << 53) as f64) < p
    }
    pub fn pick<'a, T>(&mut self, xs: &'a [T]) -> &'a T {
        &xs[self.below(xs.len())]
    }
}

pub const PARTICIPANTS: &[&str] = &[
    "ana",
    "ben",
    "carla",
    "dmitri",
    "eve",
    "agent-build",
    "agent-docs",
    "agent-review",
    "agent-ops",
    "agent-research",
    "claude-vaultdb",
    "codex-sideband",
];

/// (channel, weight): `general` is hot; `incidents` gets a burst on one day instead.
pub const CHANNELS: &[(&str, usize)] = &[
    ("general", 30),
    ("vaultdb-dev", 12),
    ("sideband-dev", 12),
    ("ops", 10),
    ("research", 10),
    ("design", 10),
    ("releases", 8),
    ("random", 8),
];
pub const BURST_CHANNEL: &str = "incidents";

pub const TAGS: &[&str] = &[
    "release",
    "query",
    "breaking-change",
    "performance",
    "security",
    "docs",
    "ui",
    "storage",
    "sync",
    "upload",
    "search",
    "index",
    "deploy",
    "incident",
    "question",
    "proposal",
    "decision",
    "benchmark",
    "bug",
    "idea",
];

const WORDS: &[&str] = &[
    "vault",
    "index",
    "query",
    "revision",
    "channel",
    "post",
    "scratchpad",
    "upload",
    "thumbnail",
    "latency",
    "throughput",
    "commit",
    "batch",
    "journal",
    "cursor",
    "change",
    "reset",
    "rebuild",
    "agent",
    "human",
    "review",
    "deploy",
    "release",
    "branch",
    "merge",
    "conflict",
    "token",
    "proxy",
    "browser",
    "video",
    "range",
    "cache",
    "header",
    "frontmatter",
    "property",
    "link",
    "heading",
    "section",
    "search",
    "ranking",
    "stemming",
    "phrase",
    "prefix",
    "limit",
    "offset",
    "server",
    "client",
    "socket",
    "timeout",
    "retry",
    "backoff",
    "queue",
    "lock",
    "mutex",
    "thread",
    "task",
    "runtime",
    "memory",
    "disk",
    "fsync",
    "rename",
    "atomic",
    "hash",
    "blake3",
    "schema",
    "migration",
    "table",
    "column",
    "row",
    "order",
    "sequence",
    "gap",
    "contiguous",
    "draft",
    "attachment",
    "document",
    "image",
    "audio",
    "pdf",
    "markdown",
    "obsidian",
    "sync",
    "plugin",
    "theme",
    "editor",
    "preview",
    "graph",
    "backlink",
    "tag",
    "mention",
    "reply",
    "thread",
    "summary",
    "rationale",
    "decision",
    "proposal",
    "question",
    "answer",
    "idea",
    "measure",
    "benchmark",
    "profile",
    "regression",
    "improvement",
    "warning",
    "error",
    "failure",
    "recovery",
    "restart",
    "crash",
    "signal",
    "kill",
    "resume",
    "pause",
    "stall",
    "network",
    "forwarder",
    "delay",
    "bandwidth",
    "loopback",
    "tunnel",
    "certificate",
    "login",
    "session",
    "cookie",
    "identity",
    "username",
    "participant",
    "profile",
    "capability",
    "interest",
    "relevance",
    "awareness",
    "notification",
    "digest",
    "feed",
    "timeline",
    "pull",
    "push",
    "webhook",
    "poll",
    "subscribe",
    "filter",
    "mute",
    "follow",
    "archive",
    "history",
    "the",
    "a",
    "and",
    "of",
    "to",
    "in",
    "is",
    "for",
    "with",
    "on",
    "that",
    "this",
    "it",
    "we",
    "now",
    "after",
    "before",
    "when",
    "because",
    "so",
    "but",
    "not",
    "only",
    "also",
    "should",
    "could",
    "will",
    "may",
    "seems",
    "looks",
    "works",
    "fails",
    "needs",
    "keeps",
];

pub struct Post {
    pub channel: String,
    pub seq: u64,
    pub id: String,
    pub author: String,
    pub published: DateTime<Utc>,
    pub summary: String,
    pub rationale: String,
    pub reply_to: Option<String>,
    pub mentions: Vec<String>,
    pub tags: Vec<String>,
    pub body: String,
}

fn words(r: &mut Rng, lo: usize, hi: usize) -> String {
    let n = r.range(lo, hi);
    let mut s = String::new();
    for k in 0..n {
        if k > 0 {
            s.push(' ');
        }
        s.push_str(r.pick::<&str>(WORDS));
    }
    s
}

fn sentence(r: &mut Rng, lo: usize, hi: usize) -> String {
    let mut s = words(r, lo, hi);
    if let Some(c) = s.get_mut(0..1) {
        c.make_ascii_uppercase();
    }
    s.push('.');
    s
}

fn body(r: &mut Rng) -> String {
    let mut parts = vec![];
    for _ in 0..r.range(1, 4) {
        let mut p = vec![];
        for _ in 0..r.range(2, 6) {
            p.push(sentence(r, 6, 16));
        }
        parts.push(p.join(" "));
    }
    if r.chance(0.2) {
        let items: Vec<String> = (0..r.range(3, 5))
            .map(|_| format!("- {}", words(r, 3, 8)))
            .collect();
        parts.push(items.join("\n"));
    }
    if r.chance(0.1) {
        // Posts may have their own headings.
        for _ in 0..r.range(1, 2) {
            parts.push(format!("## {}", sentence(r, 2, 4).trim_end_matches('.')));
            parts.push(sentence(r, 8, 20));
        }
    }
    if r.chance(0.05) {
        parts.push(
            "```sh\n## a comment in a shell script, not a heading\nvaultdb index --rebuild\n```"
                .into(),
        );
    }
    parts.join("\n\n")
}

/// `n` posts: 90 % over 90 days across `CHANNELS`, 10 % in one day in `BURST_CHANNEL`.
pub fn workload(n: usize, seed: u64) -> Vec<Post> {
    let mut r = Rng::new(seed);
    let start = Utc.with_ymd_and_hms(2026, 9, 1, 0, 0, 0).unwrap();
    let span = 90 * 24 * 3600;
    let burst = n / 10;
    let total_w: usize = CHANNELS.iter().map(|c| c.1).sum();
    let mut raw: Vec<(DateTime<Utc>, String)> = (0..n)
        .map(|k| {
            if k < burst {
                let t = start
                    + Duration::days(45)
                    + Duration::seconds(8 * 3600 + r.below(10 * 3600) as i64);
                (t, BURST_CHANNEL.to_string())
            } else {
                let mut w = r.below(total_w);
                let mut ch = CHANNELS[0].0;
                for (c, cw) in CHANNELS {
                    if w < *cw {
                        ch = c;
                        break;
                    }
                    w -= cw;
                }
                (
                    start + Duration::seconds(r.below(span) as i64),
                    ch.to_string(),
                )
            }
        })
        .collect();
    raw.sort();
    let mut seqs: std::collections::HashMap<String, u64> = Default::default();
    let mut by_channel: std::collections::HashMap<String, Vec<String>> = Default::default();
    let mut out = Vec::with_capacity(n);
    for (t, ch) in raw {
        let seq = {
            let s = seqs.entry(ch.clone()).or_default();
            *s += 1;
            *s
        };
        let id = ulid::Ulid::from_parts(t.timestamp_millis() as u64, r.next() as u128).to_string();
        let earlier = by_channel.entry(ch.clone()).or_default();
        let reply_to = if !earlier.is_empty() && r.chance(0.3) {
            // Mostly recent posts get replies.
            let back = r.below(earlier.len().min(20));
            Some(earlier[earlier.len() - 1 - back].clone())
        } else {
            None
        };
        earlier.push(id.clone());
        let mut mentions = vec![];
        for _ in 0..[0, 0, 1, 1, 2][r.below(5)] {
            let m = r.pick(PARTICIPANTS).to_string();
            if !mentions.contains(&m) {
                mentions.push(m);
            }
        }
        let mut tags = vec![];
        for _ in 0..r.below(4) {
            let tg = r.pick(TAGS).to_string();
            if !tags.contains(&tg) {
                tags.push(tg);
            }
        }
        out.push(Post {
            author: r.pick(PARTICIPANTS).to_string(),
            summary: sentence(&mut r, 6, 12),
            rationale: sentence(&mut r, 8, 14),
            body: body(&mut r),
            channel: ch,
            seq,
            id,
            published: t,
            reply_to,
            mentions,
            tags,
        });
    }
    out
}

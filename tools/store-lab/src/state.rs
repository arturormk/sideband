//! Sideband's own operational state (PLAN.md §2, §15.1): never knowledge, never in the vault.

use std::path::Path;
use std::sync::Mutex;

use rusqlite::{Connection, OptionalExtension, params};

pub struct State {
    conn: Mutex<Connection>,
}

#[derive(Debug, Clone)]
pub struct DraftFile {
    pub name: String,
    pub kind: String, // "binary" | "markdown"
    pub path: String,
    pub revision: Option<String>,
    pub content: Option<String>,
}

#[derive(Debug, Clone)]
pub struct Pending {
    pub channel: String,
    pub seq: i64,
    pub id: String,
    pub path: String,
}

impl State {
    pub fn open(path: &Path) -> anyhow::Result<Self> {
        let conn = Connection::open(path)?;
        conn.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA busy_timeout=5000;
             CREATE TABLE IF NOT EXISTS drafts(
                 id TEXT PRIMARY KEY, channel TEXT NOT NULL, author TEXT NOT NULL,
                 created TEXT NOT NULL, status TEXT NOT NULL DEFAULT 'open');
             CREATE TABLE IF NOT EXISTS draft_files(
                 draft_id TEXT NOT NULL, name TEXT NOT NULL, kind TEXT NOT NULL,
                 path TEXT NOT NULL, revision TEXT, content TEXT,
                 PRIMARY KEY(draft_id, name));
             -- The sequence log: the source of order and of 'since N' (PLAN.md §2.1).
             CREATE TABLE IF NOT EXISTS posts(
                 channel TEXT NOT NULL, seq INTEGER NOT NULL, id TEXT NOT NULL UNIQUE,
                 path TEXT NOT NULL, status TEXT NOT NULL, revision TEXT, published TEXT,
                 PRIMARY KEY(channel, seq));
             -- Every path Sideband writes; revision NULL while the write is in flight.
             CREATE TABLE IF NOT EXISTS own_writes(
                 path TEXT NOT NULL, revision TEXT, at TEXT NOT NULL);
             CREATE INDEX IF NOT EXISTS own_writes_path ON own_writes(path);
             CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);",
        )?;
        Ok(State {
            conn: Mutex::new(conn),
        })
    }

    fn c(&self) -> std::sync::MutexGuard<'_, Connection> {
        self.conn.lock().unwrap()
    }

    pub fn new_draft(
        &self,
        id: &str,
        channel: &str,
        author: &str,
        now: &str,
    ) -> anyhow::Result<()> {
        self.c().execute(
            "INSERT INTO drafts(id, channel, author, created) VALUES (?1, ?2, ?3, ?4)",
            params![id, channel, author, now],
        )?;
        Ok(())
    }

    pub fn draft(&self, id: &str) -> anyhow::Result<(String, String, String)> {
        Ok(self.c().query_row(
            "SELECT channel, author, status FROM drafts WHERE id = ?1",
            [id],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )?)
    }

    pub fn add_draft_file(&self, draft: &str, f: &DraftFile) -> anyhow::Result<()> {
        self.c().execute(
            "INSERT INTO draft_files(draft_id, name, kind, path, revision, content)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![draft, f.name, f.kind, f.path, f.revision, f.content],
        )?;
        Ok(())
    }

    pub fn draft_files(&self, draft: &str) -> anyhow::Result<Vec<DraftFile>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT name, kind, path, revision, content FROM draft_files WHERE draft_id = ?1 ORDER BY rowid",
        )?;
        let rows = st.query_map([draft], |r| {
            Ok(DraftFile {
                name: r.get(0)?,
                kind: r.get(1)?,
                path: r.get(2)?,
                revision: r.get(3)?,
                content: r.get(4)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Allocate the next seq of a channel as *pending*. The caller holds the channel's lock.
    pub fn alloc_seq(
        &self,
        channel: &str,
        id: &str,
        path_for: impl Fn(i64) -> String,
    ) -> anyhow::Result<(i64, String)> {
        let mut c = self.c();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        let seq: i64 = tx.query_row(
            "SELECT COALESCE(MAX(seq), 0) + 1 FROM posts WHERE channel = ?1",
            [channel],
            |r| r.get(0),
        )?;
        let path = path_for(seq);
        tx.execute(
            "INSERT INTO posts(channel, seq, id, path, status) VALUES (?1, ?2, ?3, ?4, 'pending')",
            params![channel, seq, id, path],
        )?;
        tx.commit()?;
        Ok((seq, path))
    }

    /// Nothing was written (a definite VaultDB error): give the seq back, so there is no gap.
    pub fn release_seq(&self, channel: &str, seq: i64) -> anyhow::Result<()> {
        self.c().execute(
            "DELETE FROM posts WHERE channel = ?1 AND seq = ?2 AND status = 'pending'",
            params![channel, seq],
        )?;
        Ok(())
    }

    pub fn mark_published(
        &self,
        channel: &str,
        seq: i64,
        revision: &str,
        at: &str,
        draft: Option<&str>,
    ) -> anyhow::Result<()> {
        let mut c = self.c();
        let tx = c.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "UPDATE posts SET status = 'published', revision = ?3, published = ?4 WHERE channel = ?1 AND seq = ?2",
            params![channel, seq, revision, at],
        )?;
        if let Some(d) = draft {
            tx.execute("UPDATE drafts SET status = 'published' WHERE id = ?1", [d])?;
        }
        tx.commit()?;
        Ok(())
    }

    pub fn pending(&self) -> anyhow::Result<Vec<Pending>> {
        let c = self.c();
        let mut st = c.prepare("SELECT channel, seq, id, path FROM posts WHERE status = 'pending' ORDER BY channel, seq")?;
        let rows = st.query_map([], |r| {
            Ok(Pending {
                channel: r.get(0)?,
                seq: r.get(1)?,
                id: r.get(2)?,
                path: r.get(3)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn published(&self, channel: &str) -> anyhow::Result<Vec<(i64, String, String)>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT seq, path, revision FROM posts WHERE channel = ?1 AND status = 'published' ORDER BY seq",
        )?;
        let rows = st.query_map([channel], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn channels(&self) -> anyhow::Result<Vec<String>> {
        let c = self.c();
        let mut st = c.prepare("SELECT DISTINCT channel FROM posts ORDER BY channel")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // --- own writes -------------------------------------------------------

    pub fn write_in_flight(&self, path: &str, at: &str) -> anyhow::Result<()> {
        self.c().execute(
            "INSERT INTO own_writes(path, revision, at) VALUES (?1, NULL, ?2)",
            params![path, at],
        )?;
        Ok(())
    }

    pub fn write_done(&self, path: &str, revision: &str) -> anyhow::Result<()> {
        self.c().execute(
            "UPDATE own_writes SET revision = ?2 WHERE rowid = (
                 SELECT rowid FROM own_writes WHERE path = ?1 AND revision IS NULL ORDER BY rowid LIMIT 1)",
            params![path, revision],
        )?;
        Ok(())
    }

    /// The write failed for certain: forget it.
    pub fn write_abandoned(&self, path: &str) -> anyhow::Result<()> {
        self.c().execute(
            "DELETE FROM own_writes WHERE rowid = (
                 SELECT rowid FROM own_writes WHERE path = ?1 AND revision IS NULL ORDER BY rowid LIMIT 1)",
            [path],
        )?;
        Ok(())
    }

    /// How a change at `path` with `revision` relates to Sideband's own writes.
    pub fn classify(&self, path: &str, revision: Option<&str>) -> anyhow::Result<Own> {
        let c = self.c();
        if let Some(rev) = revision {
            let hit: Option<i64> = c
                .query_row(
                    "SELECT 1 FROM own_writes WHERE path = ?1 AND revision = ?2",
                    params![path, rev],
                    |r| r.get(0),
                )
                .optional()?;
            if hit.is_some() {
                return Ok(Own::Yes);
            }
        }
        let inflight: Option<i64> = c
            .query_row(
                "SELECT 1 FROM own_writes WHERE path = ?1 AND revision IS NULL",
                [path],
                |r| r.get(0),
            )
            .optional()?;
        Ok(if inflight.is_some() {
            Own::InFlight
        } else {
            Own::No
        })
    }

    pub fn in_flight_writes(&self) -> anyhow::Result<Vec<String>> {
        let c = self.c();
        let mut st = c.prepare("SELECT path FROM own_writes WHERE revision IS NULL")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // --- meta -------------------------------------------------------------

    pub fn get_meta(&self, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .c()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn set_meta(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.c().execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Own {
    Yes,
    InFlight,
    No,
}

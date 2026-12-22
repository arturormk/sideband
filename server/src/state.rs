//! Sideband's own operational state (PLAN.md §2, §15.1): never knowledge, never in the vault.
//! Everything here can be lost: the sequence log is rebuilt from the posts in the vault.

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

/// A device to notify of new posts (D35), as its browser described it.
#[derive(Debug, Clone)]
pub struct PushDevice {
    pub endpoint: String,
    pub user_id: String,
    /// The session it was turned on, or last opened, in.
    pub session_id: String,
    pub p256dh: String,
    pub auth: String,
    /// `all`, or `mine`: mentions and replies.
    pub scope: String,
    pub language: String,
    pub seen: String,
}

#[derive(Debug, Clone)]
pub struct Pending {
    pub channel: String,
    pub seq: i64,
    pub id: String,
    pub path: String,
}

impl State {
    /// A consistent copy of the state at `to` (`VACUUM INTO`), safe while the server runs.
    pub fn backup(path: &Path, to: &Path) -> anyhow::Result<()> {
        anyhow::ensure!(!to.exists(), "{} exists", to.display());
        let conn = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        conn.busy_timeout(std::time::Duration::from_secs(10))?;
        let to = to
            .to_str()
            .ok_or_else(|| anyhow::anyhow!("the backup path isn't UTF-8"))?;
        conn.execute("VACUUM INTO ?1", [to])?;
        Ok(())
    }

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
             CREATE TABLE IF NOT EXISTS meta(key TEXT PRIMARY KEY, value TEXT NOT NULL);
             -- tus uploads relayed to VaultDB: VaultDB's id is Sideband's; only the owner may use it.
             CREATE TABLE IF NOT EXISTS uploads(
                 id TEXT PRIMARY KEY, user_id TEXT NOT NULL, draft_id TEXT NOT NULL,
                 name TEXT NOT NULL, path TEXT NOT NULL, length INTEGER NOT NULL,
                 created TEXT NOT NULL, revision TEXT, status TEXT NOT NULL DEFAULT 'open');
             CREATE INDEX IF NOT EXISTS uploads_draft ON uploads(draft_id);
             -- Participants seen (by LoginProxy UUID), with or without a handle yet.
             CREATE TABLE IF NOT EXISTS seen(
                 user_id TEXT PRIMARY KEY, kind TEXT NOT NULL, first_seen TEXT NOT NULL);
             -- How far each participant has read each channel (D27): the newest seq read.
             -- Delivery tracking, not knowledge: never in the vault (C30).
             CREATE TABLE IF NOT EXISTS read_marks(
                 user_id TEXT NOT NULL, channel TEXT NOT NULL, seq INTEGER NOT NULL,
                 PRIMARY KEY(user_id, channel));
             -- Devices to notify of new posts (D35), and the channels each participant muted.
             CREATE TABLE IF NOT EXISTS push_devices(
                 endpoint TEXT PRIMARY KEY, user_id TEXT NOT NULL, session_id TEXT NOT NULL,
                 p256dh TEXT NOT NULL, auth TEXT NOT NULL, scope TEXT NOT NULL,
                 language TEXT NOT NULL, seen TEXT NOT NULL);
             CREATE TABLE IF NOT EXISTS push_muted(
                 user_id TEXT NOT NULL, channel TEXT NOT NULL, PRIMARY KEY(user_id, channel));
             CREATE INDEX IF NOT EXISTS posts_id ON posts(id);
             -- Search finds posts by the file VaultDB matched.
             CREATE INDEX IF NOT EXISTS posts_path ON posts(path);
             -- Recent posts of every channel, newest first.
             CREATE INDEX IF NOT EXISTS posts_published ON posts(published, id);",
        )?;
        // Added after the first trial's state was made: a post's old place, once it moved.
        let has_moved_to: bool = conn.query_row(
            "SELECT COUNT(*) FROM pragma_table_info('posts') WHERE name = 'moved_to'",
            [],
            |r| r.get::<_, i64>(0),
        )? > 0;
        if !has_moved_to {
            conn.execute_batch("ALTER TABLE posts ADD COLUMN moved_to TEXT;")?;
        }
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

    /// `(channel, author, status, created)`, or `None`.
    pub fn draft(&self, id: &str) -> anyhow::Result<Option<Draft>> {
        Ok(self
            .c()
            .query_row(
                "SELECT channel, author, status, created FROM drafts WHERE id = ?1",
                [id],
                |r| {
                    Ok(Draft {
                        id: id.to_string(),
                        channel: r.get(0)?,
                        author: r.get(1)?,
                        status: r.get(2)?,
                        created: r.get(3)?,
                    })
                },
            )
            .optional()?)
    }

    /// Open drafts created before `cutoff` (RFC 3339 UTC).
    pub fn stale_drafts(&self, cutoff: &str) -> anyhow::Result<Vec<String>> {
        let c = self.c();
        let mut st = c.prepare("SELECT id FROM drafts WHERE status = 'open' AND created < ?1")?;
        let rows = st.query_map([cutoff], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_draft_status(&self, id: &str, status: &str) -> anyhow::Result<()> {
        self.c().execute(
            "UPDATE drafts SET status = ?2 WHERE id = ?1",
            params![id, status],
        )?;
        Ok(())
    }

    pub fn remove_draft_file(&self, draft: &str, name: &str) -> anyhow::Result<()> {
        self.c().execute(
            "DELETE FROM draft_files WHERE draft_id = ?1 AND name = ?2",
            params![draft, name],
        )?;
        Ok(())
    }

    /// A deleted attachment (D19): forget its name wherever the state keeps it (the draft it
    /// was uploaded into, its upload), so the state doesn't keep naming it. Its own write
    /// stays until pruned: the `changes` follower must recognise the deletion as Sideband's.
    pub fn forget_file(&self, path: &str) -> anyhow::Result<()> {
        let c = self.c();
        c.execute("DELETE FROM draft_files WHERE path = ?1", [path])?;
        c.execute("DELETE FROM uploads WHERE path = ?1", [path])?;
        Ok(())
    }

    // --- uploads ----------------------------------------------------------

    pub fn add_upload(&self, u: &Upload) -> anyhow::Result<()> {
        self.c().execute(
            "INSERT INTO uploads(id, user_id, draft_id, name, path, length, created)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![
                u.id,
                u.user_id,
                u.draft_id,
                u.name,
                u.path,
                u.length as i64,
                u.created
            ],
        )?;
        Ok(())
    }

    pub fn upload(&self, id: &str) -> anyhow::Result<Option<Upload>> {
        Ok(self
            .c()
            .query_row(
                "SELECT id, user_id, draft_id, name, path, length, created, revision, status
                 FROM uploads WHERE id = ?1",
                [id],
                upload_row,
            )
            .optional()?)
    }

    pub fn draft_uploads(&self, draft: &str) -> anyhow::Result<Vec<Upload>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT id, user_id, draft_id, name, path, length, created, revision, status
             FROM uploads WHERE draft_id = ?1 ORDER BY rowid",
        )?;
        let rows = st.query_map([draft], upload_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Is an upload still open at this path?
    pub fn upload_path_open(&self, path: &str) -> anyhow::Result<bool> {
        Ok(self
            .c()
            .query_row(
                "SELECT 1 FROM uploads WHERE path = ?1 AND status = 'open'",
                [path],
                |_| Ok(()),
            )
            .optional()?
            .is_some())
    }

    pub fn set_upload(&self, id: &str, status: &str, revision: Option<&str>) -> anyhow::Result<()> {
        self.c().execute(
            "UPDATE uploads SET status = ?2, revision = COALESCE(?3, revision) WHERE id = ?1",
            params![id, status, revision],
        )?;
        Ok(())
    }

    // --- participants seen --------------------------------------------------

    /// Record a participant the first time it is seen. True if it was new.
    pub fn saw(&self, user_id: &str, kind: &str, now: &str) -> anyhow::Result<bool> {
        Ok(self.c().execute(
            "INSERT OR IGNORE INTO seen(user_id, kind, first_seen) VALUES (?1, ?2, ?3)",
            params![user_id, kind, now],
        )? == 1)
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

    /// The post at (channel, seq) is now at this revision: Sideband edited it (D17).
    pub fn set_revision(&self, channel: &str, seq: i64, revision: &str) -> anyhow::Result<()> {
        self.c().execute(
            "UPDATE posts SET revision = ?3 WHERE channel = ?1 AND seq = ?2 AND status = 'published'",
            params![channel, seq, revision],
        )?;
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

    /// Published posts of a channel with `after < seq < before`, ascending, at most `limit`
    /// (the newest ones when `newest` is set).
    pub fn published_range(
        &self,
        channel: &str,
        after: i64,
        before: i64,
        limit: i64,
        newest: bool,
    ) -> anyhow::Result<Vec<LogEntry>> {
        let c = self.c();
        let order = if newest { "DESC" } else { "ASC" };
        let mut st = c.prepare(&format!(
            "SELECT channel, seq, id, path, revision, published FROM posts
             WHERE channel = ?1 AND status = 'published' AND seq > ?2 AND seq < ?3
             ORDER BY seq {order} LIMIT ?4"
        ))?;
        let rows = st.query_map(params![channel, after, before, limit], log_row)?;
        let mut v: Vec<LogEntry> = rows.collect::<Result<_, _>>()?;
        if newest {
            v.reverse();
        }
        Ok(v)
    }

    /// Published posts of every channel, newest first, at most `limit`: all of them, or those
    /// published before the post `before` (by publication time, then id, so posts published in
    /// the same second are neither skipped nor repeated).
    pub fn recent(&self, before: Option<&LogEntry>, limit: i64) -> anyhow::Result<Vec<LogEntry>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT channel, seq, id, path, revision, published FROM posts
             WHERE status = 'published' AND published IS NOT NULL AND moved_to IS NULL
               AND (?1 IS NULL OR (published, id) < (?1, ?2))
             ORDER BY published DESC, id DESC LIMIT ?3",
        )?;
        let (p, i) = match before {
            Some(e) => (e.published.as_deref(), Some(e.id.as_str())),
            None => (None, None),
        };
        let rows = st.query_map(params![p, i, limit], log_row)?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The published post whose file is at `path` (where it is now, not a place it left).
    pub fn post_by_path(&self, path: &str) -> anyhow::Result<Option<LogEntry>> {
        Ok(self
            .c()
            .query_row(
                "SELECT channel, seq, id, path, revision, published FROM posts
                 WHERE path = ?1 AND status = 'published' AND moved_to IS NULL",
                [path],
                log_row,
            )
            .optional()?)
    }

    pub fn post_by_id(&self, id: &str) -> anyhow::Result<Option<LogEntry>> {
        Ok(self
            .c()
            .query_row(
                "SELECT channel, seq, id, path, revision, published FROM posts
                 WHERE id = ?1 AND status = 'published'",
                [id],
                log_row,
            )
            .optional()?)
    }

    /// The highest published seq of a channel (0 for none).
    pub fn last_seq(&self, channel: &str) -> anyhow::Result<i64> {
        Ok(self.c().query_row(
            "SELECT COALESCE(MAX(seq), 0) FROM posts WHERE channel = ?1 AND status = 'published'",
            [channel],
            |r| r.get(0),
        )?)
    }

    /// How many posts a channel holds: published ones, not the notes left where posts moved away.
    pub fn post_count(&self, channel: &str) -> anyhow::Result<i64> {
        Ok(self.c().query_row(
            "SELECT COUNT(*) FROM posts
             WHERE channel = ?1 AND status = 'published' AND moved_to IS NULL",
            [channel],
            |r| r.get(0),
        )?)
    }

    /// A post is moving out of its place: the place becomes the note that says where it went
    /// (`stub`, with its own id), its revision unknown (NULL) until the move is settled.
    pub fn begin_move(
        &self,
        channel: &str,
        seq: i64,
        post: &str,
        stub: &str,
    ) -> anyhow::Result<()> {
        let n = self.c().execute(
            "UPDATE posts SET id = ?4, moved_to = ?3, revision = NULL
             WHERE channel = ?1 AND seq = ?2 AND id = ?3 AND status = 'published'",
            params![channel, seq, post, stub],
        )?;
        if n != 1 {
            anyhow::bail!("{channel} seq {seq} is not post {post}");
        }
        Ok(())
    }

    /// The move of `post` was written: its old place now holds the note at `revision`.
    pub fn finish_move(&self, channel: &str, seq: i64, revision: &str) -> anyhow::Result<()> {
        self.c().execute(
            "UPDATE posts SET revision = ?3 WHERE channel = ?1 AND seq = ?2",
            params![channel, seq, revision],
        )?;
        Ok(())
    }

    /// Moves of `post` begun but not settled: (channel, seq, path) of its old places.
    pub fn unsettled_moves(&self, post: &str) -> anyhow::Result<Vec<(String, i64, String)>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT channel, seq, path FROM posts WHERE moved_to = ?1 AND revision IS NULL",
        )?;
        let rows = st.query_map([post], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// The move of `post` didn't happen: its old place is the post again.
    pub fn undo_move(&self, channel: &str, seq: i64, post: &str) -> anyhow::Result<()> {
        self.c().execute(
            "UPDATE posts SET id = moved_to, moved_to = NULL
             WHERE channel = ?1 AND seq = ?2 AND moved_to = ?3 AND revision IS NULL",
            params![channel, seq, post],
        )?;
        Ok(())
    }

    /// Record the note left where a post was, found in the vault (state rebuilt).
    pub fn import_moved(&self, e: &LogEntry, post: &str) -> anyhow::Result<bool> {
        Ok(self.c().execute(
            "INSERT OR IGNORE INTO posts(channel, seq, id, path, status, revision, published, moved_to)
             VALUES (?1, ?2, ?3, ?4, 'published', ?5, ?6, ?7)",
            params![e.channel, e.seq, e.id, e.path, e.revision, e.published, post],
        )? == 1)
    }

    /// Record a post found in the vault but not in the log (state rebuilt from the vault).
    pub fn import_post(&self, e: &LogEntry) -> anyhow::Result<bool> {
        Ok(self.c().execute(
            "INSERT OR IGNORE INTO posts(channel, seq, id, path, status, revision, published)
             VALUES (?1, ?2, ?3, ?4, 'published', ?5, ?6)",
            params![e.channel, e.seq, e.id, e.path, e.revision, e.published],
        )? == 1)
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

    /// A write already made, with the revision it returned (one not marked in flight first:
    /// `sideband rename-channel`, with the server stopped).
    pub fn own_write(&self, path: &str, revision: &str, at: &str) -> anyhow::Result<()> {
        self.c().execute(
            "INSERT INTO own_writes(path, revision, at) VALUES (?1, ?2, ?3)",
            params![path, revision, at],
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

    /// Forget finished own writes older than `cutoff`: VaultDB keeps changes for 7 days, so
    /// older ones can't be reported again (a `reset` comes instead).
    pub fn prune_own_writes(&self, cutoff: &str) -> anyhow::Result<usize> {
        Ok(self.c().execute(
            "DELETE FROM own_writes WHERE revision IS NOT NULL AND at < ?1",
            [cutoff],
        )?)
    }

    pub fn in_flight_writes(&self) -> anyhow::Result<Vec<String>> {
        let c = self.c();
        let mut st = c.prepare("SELECT path FROM own_writes WHERE revision IS NULL")?;
        let rows = st.query_map([], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    // --- renaming a channel (offline) ---------------------------------------

    /// Uploads still open (bytes on their way) to a path under `prefix`.
    pub fn open_uploads_under(&self, prefix: &str) -> anyhow::Result<i64> {
        Ok(self.c().query_row(
            "SELECT COUNT(*) FROM uploads
             WHERE status = 'open' AND substr(path, 1, length(?1)) = ?1",
            [prefix],
            |r| r.get(0),
        )?)
    }

    /// What `rename_channel` would change: posts in the log, drafts, their files and uploads.
    pub fn channel_rows(&self, channel: &str, prefix: &str) -> anyhow::Result<[i64; 4]> {
        let c = self.c();
        let n = |sql: &str, v: &str| c.query_row(sql, [v], |r| r.get::<_, i64>(0));
        Ok([
            n("SELECT COUNT(*) FROM posts WHERE channel = ?1", channel)?,
            n("SELECT COUNT(*) FROM drafts WHERE channel = ?1", channel)?,
            n(
                "SELECT COUNT(*) FROM draft_files WHERE substr(path, 1, length(?1)) = ?1",
                prefix,
            )?,
            n(
                "SELECT COUNT(*) FROM uploads WHERE substr(path, 1, length(?1)) = ?1",
                prefix,
            )?,
        ])
    }

    /// A channel renamed in the sequence log, drafts, draft files and uploads: its name, and
    /// `old_prefix` → `new_prefix` at the start of paths. One transaction. Returns the rows
    /// changed, as `channel_rows`.
    pub fn rename_channel(
        &self,
        old: &str,
        new: &str,
        old_prefix: &str,
        new_prefix: &str,
    ) -> anyhow::Result<[usize; 4]> {
        let mut c = self.c();
        let tx = c.transaction()?;
        let path = |table: &str| {
            format!(
                "UPDATE {table} SET path = ?2 || substr(path, length(?1) + 1)
                 WHERE substr(path, 1, length(?1)) = ?1"
            )
        };
        let posts = tx.execute(
            "UPDATE posts SET channel = ?2, path = ?4 || substr(path, length(?3) + 1)
             WHERE channel = ?1",
            params![old, new, old_prefix, new_prefix],
        )?;
        let drafts = tx.execute(
            "UPDATE drafts SET channel = ?2 WHERE channel = ?1",
            params![old, new],
        )?;
        tx.execute(
            "UPDATE read_marks SET channel = ?2 WHERE channel = ?1",
            params![old, new],
        )?;
        tx.execute(
            "UPDATE OR REPLACE push_muted SET channel = ?2 WHERE channel = ?1",
            params![old, new],
        )?;
        let files = tx.execute(&path("draft_files"), params![old_prefix, new_prefix])?;
        let uploads = tx.execute(&path("uploads"), params![old_prefix, new_prefix])?;
        tx.commit()?;
        Ok([posts, drafts, files, uploads])
    }

    // --- renaming a handle (offline, D31) -----------------------------------

    /// Paths in the sequence log ending in `suffix` (a post's file named by its author).
    pub fn log_paths_ending(&self, suffix: &str) -> anyhow::Result<Vec<String>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT path FROM posts
             WHERE length(path) > length(?1) AND substr(path, -length(?1)) = ?1
             ORDER BY path",
        )?;
        let rows = st.query_map([suffix], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Drafts started by `author`.
    pub fn drafts_by(&self, author: &str) -> anyhow::Result<i64> {
        Ok(self.c().query_row(
            "SELECT COUNT(*) FROM drafts WHERE author = ?1",
            [author],
            |r| r.get(0),
        )?)
    }

    /// A handle renamed in Sideband's state: the log's paths (`moved`: old path → new) and
    /// drafts' authors. One transaction. Returns [log rows, drafts] changed.
    pub fn rename_handle(
        &self,
        old: &str,
        new: &str,
        moved: &[(String, String)],
    ) -> anyhow::Result<[usize; 2]> {
        let mut c = self.c();
        let tx = c.transaction()?;
        let mut posts = 0;
        for (from, to) in moved {
            posts += tx.execute(
                "UPDATE posts SET path = ?2 WHERE path = ?1",
                params![from, to],
            )?;
        }
        let drafts = tx.execute(
            "UPDATE drafts SET author = ?2 WHERE author = ?1",
            params![old, new],
        )?;
        tx.commit()?;
        Ok([posts, drafts])
    }

    /// A folder of attachments moved (`sideband refile`, D18): `old_prefix` → `new_prefix` at
    /// the start of draft files' and uploads' paths. One transaction. Returns the rows changed.
    pub fn refile(&self, old_prefix: &str, new_prefix: &str) -> anyhow::Result<[usize; 2]> {
        let mut c = self.c();
        let tx = c.transaction()?;
        let path = |table: &str| {
            format!(
                "UPDATE {table} SET path = ?2 || substr(path, length(?1) + 1)
                 WHERE substr(path, 1, length(?1)) = ?1"
            )
        };
        let files = tx.execute(&path("draft_files"), params![old_prefix, new_prefix])?;
        let uploads = tx.execute(&path("uploads"), params![old_prefix, new_prefix])?;
        tx.commit()?;
        Ok([files, uploads])
    }

    // --- read marks (D27) ---------------------------------------------------

    /// How far a participant has read: channel → the newest seq read.
    pub fn read_marks(&self, user_id: &str) -> anyhow::Result<Vec<(String, i64)>> {
        let c = self.c();
        let mut st = c.prepare("SELECT channel, seq FROM read_marks WHERE user_id = ?1")?;
        let rows = st.query_map([user_id], |r| Ok((r.get(0)?, r.get(1)?)))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Read up to `seq` in these channels. A mark only moves forward, so two tabs never undo
    /// each other. One transaction.
    pub fn mark_read(&self, user_id: &str, marks: &[(String, i64)]) -> anyhow::Result<()> {
        let mut c = self.c();
        let tx = c.transaction()?;
        for (channel, seq) in marks {
            tx.execute(
                "INSERT INTO read_marks(user_id, channel, seq) VALUES (?1, ?2, ?3)
                 ON CONFLICT(user_id, channel) DO UPDATE SET seq = MAX(seq, excluded.seq)",
                params![user_id, channel, seq],
            )?;
        }
        tx.commit()?;
        Ok(())
    }

    /// A participant published `seq`: if they had read everything before it, they have read it
    /// too (their own post is nothing new to them). Otherwise their mark stays.
    pub fn read_own_post(&self, user_id: &str, channel: &str, seq: i64) -> anyhow::Result<()> {
        self.c().execute(
            "INSERT INTO read_marks(user_id, channel, seq)
             SELECT ?1, ?2, ?3
             WHERE COALESCE((SELECT seq FROM read_marks WHERE user_id = ?1 AND channel = ?2), 0)
                >= COALESCE((SELECT MAX(seq) FROM posts
                             WHERE channel = ?2 AND status = 'published' AND seq < ?3), 0)
             ON CONFLICT(user_id, channel) DO UPDATE SET seq = MAX(seq, excluded.seq)",
            params![user_id, channel, seq],
        )?;
        Ok(())
    }

    // --- push notifications (D35) --------------------------------------------

    /// Add a device or refresh it; a participant keeps the `most` seen last. An endpoint is one
    /// browser's: whoever turned notifications on there last has it.
    pub fn save_push_device(&self, d: &PushDevice, most: usize) -> anyhow::Result<()> {
        let mut c = self.c();
        let tx = c.transaction()?;
        tx.execute(
            "INSERT OR REPLACE INTO push_devices
                 (endpoint, user_id, session_id, p256dh, auth, scope, language, seen)
             VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
            params![
                d.endpoint,
                d.user_id,
                d.session_id,
                d.p256dh,
                d.auth,
                d.scope,
                d.language,
                d.seen
            ],
        )?;
        tx.execute(
            "DELETE FROM push_devices WHERE user_id = ?1 AND endpoint NOT IN
                 (SELECT endpoint FROM push_devices WHERE user_id = ?1
                  ORDER BY seen DESC, rowid DESC LIMIT ?2)",
            params![d.user_id, most as i64],
        )?;
        tx.commit()?;
        Ok(())
    }

    pub fn push_devices(&self) -> anyhow::Result<Vec<PushDevice>> {
        let c = self.c();
        let mut st = c.prepare(
            "SELECT endpoint, user_id, session_id, p256dh, auth, scope, language, seen
             FROM push_devices",
        )?;
        let rows = st.query_map([], |r| {
            Ok(PushDevice {
                endpoint: r.get(0)?,
                user_id: r.get(1)?,
                session_id: r.get(2)?,
                p256dh: r.get(3)?,
                auth: r.get(4)?,
                scope: r.get(5)?,
                language: r.get(6)?,
                seen: r.get(7)?,
            })
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    /// Forget a device: `user_id`'s, or, once its push service says it is gone, anyone's.
    pub fn drop_push_device(&self, endpoint: &str, user_id: Option<&str>) -> anyhow::Result<()> {
        self.c().execute(
            "DELETE FROM push_devices WHERE endpoint = ?1 AND (?2 IS NULL OR user_id = ?2)",
            params![endpoint, user_id],
        )?;
        Ok(())
    }

    /// A session ended: the device it was on is no longer notified.
    pub fn drop_push_session(&self, session_id: &str) -> anyhow::Result<usize> {
        Ok(self.c().execute(
            "DELETE FROM push_devices WHERE session_id = ?1",
            [session_id],
        )?)
    }

    /// Forget the devices last seen before `cutoff` (RFC 3339 UTC).
    pub fn drop_stale_push_devices(&self, cutoff: &str) -> anyhow::Result<usize> {
        Ok(self
            .c()
            .execute("DELETE FROM push_devices WHERE seen < ?1", [cutoff])?)
    }

    pub fn push_muted(&self, user_id: &str) -> anyhow::Result<Vec<String>> {
        let c = self.c();
        let mut st =
            c.prepare("SELECT channel FROM push_muted WHERE user_id = ?1 ORDER BY channel")?;
        let rows = st.query_map([user_id], |r| r.get(0))?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn set_push_muted(&self, user_id: &str, channel: &str, muted: bool) -> anyhow::Result<()> {
        self.c().execute(
            if muted {
                "INSERT OR IGNORE INTO push_muted(user_id, channel) VALUES (?1, ?2)"
            } else {
                "DELETE FROM push_muted WHERE user_id = ?1 AND channel = ?2"
            },
            params![user_id, channel],
        )?;
        Ok(())
    }

    // --- meta -------------------------------------------------------------

    pub fn get_meta(&self, key: &str) -> anyhow::Result<Option<String>> {
        Ok(self
            .c()
            .query_row("SELECT value FROM meta WHERE key = ?1", [key], |r| r.get(0))
            .optional()?)
    }

    pub fn clear_meta(&self, key: &str) -> anyhow::Result<()> {
        self.c().execute("DELETE FROM meta WHERE key = ?1", [key])?;
        Ok(())
    }

    pub fn set_meta(&self, key: &str, value: &str) -> anyhow::Result<()> {
        self.c().execute(
            "INSERT INTO meta(key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            params![key, value],
        )?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct Draft {
    pub id: String,
    pub channel: String,
    pub author: String,
    pub status: String,
    pub created: String,
}

#[derive(Debug, Clone)]
pub struct Upload {
    pub id: String,
    pub user_id: String,
    pub draft_id: String,
    pub name: String,
    pub path: String,
    pub length: u64,
    pub created: String,
    pub revision: Option<String>,
    /// `open`, `done`, `cancelled`.
    pub status: String,
}

fn upload_row(r: &rusqlite::Row) -> rusqlite::Result<Upload> {
    Ok(Upload {
        id: r.get(0)?,
        user_id: r.get(1)?,
        draft_id: r.get(2)?,
        name: r.get(3)?,
        path: r.get(4)?,
        length: r.get::<_, i64>(5)? as u64,
        created: r.get(6)?,
        revision: r.get(7)?,
        status: r.get(8)?,
    })
}

/// A published post in the sequence log.
#[derive(Debug, Clone)]
pub struct LogEntry {
    pub channel: String,
    pub seq: i64,
    pub id: String,
    pub path: String,
    pub revision: Option<String>,
    pub published: Option<String>,
}

fn log_row(r: &rusqlite::Row) -> rusqlite::Result<LogEntry> {
    Ok(LogEntry {
        channel: r.get(0)?,
        seq: r.get(1)?,
        id: r.get(2)?,
        path: r.get(3)?,
        revision: r.get(4)?,
        published: r.get(5)?,
    })
}

#[derive(Debug, PartialEq, Eq, Clone, Copy)]
pub enum Own {
    Yes,
    InFlight,
    No,
}

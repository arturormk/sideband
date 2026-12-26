//! The server's shared state, its error type and its events.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, RwLock};
use std::time::Instant;

use axum::Json;
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Serialize;
use serde_json::{Value, json};
use tokio::sync::{Mutex as AsyncMutex, broadcast};

use crate::channels::Registry;
use crate::config::Config;
use crate::participants::Directory;
use crate::render::Vault;
use crate::state::State;
use crate::vaultdb::{self, VaultDb};

pub struct App {
    pub cfg: Config,
    pub db: VaultDb,
    pub st: State,
    pub events: broadcast::Sender<Event>,
    /// Participants with a handle, from `Participants/*.md` in the vault.
    pub people: RwLock<Directory>,
    /// Channels, from `Channels/*/_channel.md` in the vault (D13).
    pub channels: RwLock<Registry>,
    /// The vault's files, for resolving links in Markdown.
    pub files: RwLock<Vault>,
    /// Channel documents: chains of post attachments (D22), a cache of posts' frontmatter.
    pub docs: RwLock<crate::documents::Index>,
    pub cleaner: ammonia::Builder<'static>,
    /// Parsed posts by `path@revision`: posts never change (C16).
    pub post_cache: Mutex<HashMap<String, Arc<Value>>>,
    channel_locks: Mutex<HashMap<String, Arc<AsyncMutex<()>>>>,
    /// Held while a handle is chosen, so two can't take the same one.
    pub handle_lock: AsyncMutex<()>,
    limits: Mutex<HashMap<(String, &'static str), Bucket>>,
    /// Map tiles, fetched and cached (D23); None when maps are off.
    pub tiles: Option<crate::tiles::Tiles>,
    /// Channels whose map picture is to be drawn again (`snapshot::run` takes the receiver).
    #[allow(clippy::type_complexity)]
    pub snapshots: (
        tokio::sync::mpsc::UnboundedSender<String>,
        Mutex<Option<tokio::sync::mpsc::UnboundedReceiver<String>>>,
    ),
    /// Push notifications to people's devices (D35); None when they are off.
    pub push: Option<crate::push::Push>,
    /// The installed app's name and icon, from `Sideband/` in the vault (D39).
    pub branding: RwLock<crate::branding::Branding>,
    /// Held while they are changed or read again.
    pub branding_lock: AsyncMutex<()>,
}

/// Something that happened, for live clients (SSE). Clients fetch the details.
#[derive(Debug, Clone, Serialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum Event {
    Post {
        channel: String,
        seq: i64,
        id: String,
        author: String,
    },
    /// Its author edited post `id` (D17): fetch it again. Not a new post.
    Edited {
        channel: String,
        seq: i64,
        id: String,
        author: String,
    },
    /// `by`, its author or an administrator, deleted post `id` (D20, D36): fetch it again; its
    /// place stays, as a note.
    Deleted {
        channel: String,
        seq: i64,
        id: String,
        author: String,
        by: String,
    },
    /// An attachment of post `id` was deleted for good, by `by` (D19): fetch it again.
    AttachmentRemoved {
        channel: String,
        seq: i64,
        id: String,
        by: String,
    },
    Scratchpad {
        channel: String,
        author: String,
    },
    Participant {
        handle: String,
    },
    /// `handle` flagged a post or took a flag away (D32), in Sideband or in the vault: fetch
    /// the flags again.
    Flags {
        handle: String,
    },
    /// Posts (`ids`) moved from `channel` to `to`; each left a note in its old place. The new
    /// places come as `post` events of `to`.
    Moved {
        channel: String,
        to: String,
        ids: Vec<String>,
    },
    /// A channel was created, or its topic, description or archived state changed.
    Channel {
        name: String,
    },
    /// A wiki page was saved, retitled (`to`: its new name) or deleted (D26), in Sideband or
    /// outside it. Fetch it, or the wiki's list, again.
    Wiki {
        channel: String,
        page: String,
        action: String,
        #[serde(skip_serializing_if = "Option::is_none")]
        to: Option<String>,
    },
    /// The installed app's name or icon changed (D39): fetch `/api/app` again.
    App,
    /// A file Sideband manages was changed outside Sideband (PLAN.md §2: flagged).
    External {
        path: String,
        kind: String,
        action: String,
    },
}

impl App {
    pub fn new(cfg: Config, db: VaultDb, st: State) -> App {
        let tiles = crate::tiles::Tiles::new(&cfg.maps, &cfg.server.state)
            .unwrap_or_else(|e| panic!("the map tile client: {e}"));
        let push = crate::push::Push::new(&cfg.push, &st)
            .unwrap_or_else(|e| panic!("push notifications: {e:#}"));
        let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
        App {
            push,
            branding: RwLock::default(),
            branding_lock: AsyncMutex::new(()),
            tiles,
            snapshots: (tx, Mutex::new(Some(rx))),
            cfg,
            db,
            st,
            events: broadcast::channel(1024).0,
            people: RwLock::new(Directory::default()),
            channels: RwLock::new(Registry::default()),
            files: RwLock::new(Vault::default()),
            docs: RwLock::new(crate::documents::Index::default()),
            cleaner: crate::render::cleaner(),
            post_cache: Mutex::new(HashMap::new()),
            channel_locks: Mutex::new(HashMap::new()),
            handle_lock: AsyncMutex::new(()),
            limits: Mutex::new(HashMap::new()),
        }
    }

    pub fn emit(&self, e: Event) {
        // No receivers is fine: nobody is connected.
        let _ = self.events.send(e);
    }

    /// Draw `channel`'s map picture again, soon (D23): its view changed.
    pub fn redraw_map(&self, channel: &str) {
        if self.tiles.is_some() {
            let _ = self.snapshots.0.send(channel.to_string());
        }
    }

    pub fn channel_lock(&self, channel: &str) -> Arc<AsyncMutex<()>> {
        self.channel_locks
            .lock()
            .unwrap()
            .entry(channel.to_string())
            .or_default()
            .clone()
    }

    /// A channel the vault describes, archived or not: it can be read.
    pub fn has_channel(&self, channel: &str) -> bool {
        self.channels.read().unwrap().get(channel).is_some()
    }

    /// A channel that takes posts and scratchpad edits: it exists and isn't archived.
    pub fn open_channel(&self, channel: &str) -> Result<(), ApiError> {
        match self.channels.read().unwrap().get(channel) {
            None => Err(ApiError::not_found("no such channel")),
            Some(c) if c.archived => Err(ApiError::new(
                409,
                "archived",
                "this channel is archived; bring it back to write in it",
            )),
            Some(_) => Ok(()),
        }
    }

    /// Render Markdown from a note in `note_dir` for the browser (D12).
    pub fn render(&self, md: &str, note_dir: &str) -> String {
        let files = self.files.read().unwrap();
        crate::render::render(md, note_dir, &files, &self.cleaner)
    }

    /// A token bucket per participant and action: `per_minute`, bursting to the same (C25).
    pub fn allow(&self, who: &str, action: &'static str, per_minute: u32) -> Result<(), ApiError> {
        if per_minute == 0 {
            return Ok(());
        }
        let cap = per_minute as f64;
        let mut m = self.limits.lock().unwrap();
        let b = m.entry((who.to_string(), action)).or_insert(Bucket {
            tokens: cap,
            at: Instant::now(),
        });
        let now = Instant::now();
        b.tokens = (b.tokens + now.duration_since(b.at).as_secs_f64() * cap / 60.0).min(cap);
        b.at = now;
        if b.tokens < 1.0 {
            let wait = ((1.0 - b.tokens) * 60.0 / cap).ceil();
            return Err(ApiError::new(
                429,
                "rate_limited",
                format!("too many; try again in {wait} s"),
            ));
        }
        b.tokens -= 1.0;
        Ok(())
    }
}

struct Bucket {
    tokens: f64,
    at: Instant,
}

pub fn now() -> String {
    chrono::Utc::now().format("%Y-%m-%dT%H:%M:%SZ").to_string()
}

pub type Shared = Arc<App>;

/// An error answered as `{"error": {"kind", "message", ...}}`, as VaultDB does.
#[derive(Debug)]
pub struct ApiError {
    pub status: u16,
    pub kind: String,
    pub message: String,
    pub extra: Option<Value>,
}

impl ApiError {
    pub fn new(status: u16, kind: &str, message: impl Into<String>) -> ApiError {
        ApiError {
            status,
            kind: kind.into(),
            message: message.into(),
            extra: None,
        }
    }
    pub fn bad(message: impl Into<String>) -> ApiError {
        ApiError::new(400, "bad_request", message)
    }
    pub fn not_found(message: impl Into<String>) -> ApiError {
        ApiError::new(404, "not_found", message)
    }
    pub fn with(mut self, extra: Value) -> ApiError {
        self.extra = Some(extra);
        self
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> Response {
        let mut err = json!({ "kind": self.kind, "message": self.message });
        if let Some(Value::Object(m)) = self.extra {
            for (k, v) in m {
                err[k] = v;
            }
        }
        let status = StatusCode::from_u16(self.status).unwrap_or(StatusCode::INTERNAL_SERVER_ERROR);
        (status, Json(json!({ "error": err }))).into_response()
    }
}

impl From<anyhow::Error> for ApiError {
    fn from(e: anyhow::Error) -> ApiError {
        if let Some(v) = e.downcast_ref::<vaultdb::Error>() {
            // The chain (context, VaultDB's URL, the token file) is for the log, not clients.
            if !matches!(v, vaultdb::Error::Api { .. }) {
                tracing::warn!("{e:#}");
            }
            return ApiError::from_vaultdb(v);
        }
        tracing::error!("internal error: {e:#}");
        ApiError::new(500, "internal", "internal error (see the server's log)")
    }
}

impl From<vaultdb::Error> for ApiError {
    fn from(e: vaultdb::Error) -> ApiError {
        ApiError::from_vaultdb(&e)
    }
}

impl ApiError {
    fn from_vaultdb(e: &vaultdb::Error) -> ApiError {
        match e {
            vaultdb::Error::Api {
                status,
                kind,
                message,
                conflict_copies,
            } => {
                let status = match *status {
                    400 | 404 | 409 | 412 | 413 | 415 => *status,
                    503 => 503,
                    _ => 502,
                };
                let mut a = ApiError::new(status, kind, format!("vault: {message}"));
                if !conflict_copies.is_empty() {
                    a.extra = Some(json!({ "conflict_copies": conflict_copies }));
                }
                a
            }
            vaultdb::Error::Unsent(_) | vaultdb::Error::Token(_) => {
                tracing::warn!("VaultDB unavailable: {e}");
                ApiError::new(
                    503,
                    "unavailable",
                    "the vault is unavailable; nothing was changed",
                )
            }
            vaultdb::Error::Transport(_) => {
                tracing::warn!("VaultDB answer lost: {e}");
                ApiError::new(
                    503,
                    "unavailable",
                    "the vault did not answer; the outcome is unknown",
                )
            }
            vaultdb::Error::Version(_) => {
                tracing::error!("{e}");
                ApiError::new(
                    503,
                    "unavailable",
                    "the vault is unavailable; nothing was changed",
                )
            }
        }
    }
}

pub type ApiResult<T> = Result<T, ApiError>;

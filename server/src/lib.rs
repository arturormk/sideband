//! Sideband server (PLAN.md §2): one vault through one `vaultdb serve` (D1, D2), reached only
//! through LoginProxy on a Unix socket (D11).

// API errors carry a message and details for the client; their size doesn't matter here.
#![allow(clippy::result_large_err)]

pub mod api;
pub mod app;
pub mod branding;
pub mod channels;
pub mod config;
pub mod deletions;
pub mod documents;
pub mod edits;
pub mod files;
pub mod flags;
pub mod follow;
pub mod identity;
pub mod layout;
pub mod mcp;
pub mod moves;
pub mod names;
pub mod participants;
pub mod posts;
pub mod push;
pub mod refile;
pub mod removals;
pub mod rename;
pub mod rename_handle;
pub mod render;
pub mod scratchpad;
pub mod search;
pub mod snapshot;
pub mod state;
pub mod tiles;
pub mod uploads;
pub mod vaultdb;
pub mod web;
pub mod wiki;

use std::sync::Arc;

use anyhow::Context;

use crate::app::{App, Shared};
use crate::config::Config;

/// Open the state, reach VaultDB, recover, and load the vault: everything before serving.
/// Returns the app and the `changes` cursor to follow from.
pub async fn start(cfg: Config) -> anyhow::Result<(Shared, String)> {
    if let Some(dir) = cfg.server.state.parent()
        && !dir.as_os_str().is_empty()
    {
        std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    }
    let st = state::State::open(&cfg.server.state)
        .with_context(|| format!("opening {}", cfg.server.state.display()))?;
    // A handle rename cut short (D31): its old handle is free while posts still name it.
    if let Some(m) = st.get_meta(rename_handle::UNFINISHED)? {
        anyhow::bail!(
            "a handle rename ({m}: old, new) is unfinished: run `sideband rename-handle` with \
             those names again to finish it, then start the server"
        );
    }
    let db = connect(&cfg).await?;
    tracing::info!("VaultDB {} at {}", db.version, cfg.vaultdb.url);
    let app = Arc::new(App::new(cfg, db, st));

    for line in posts::reconcile(&app)
        .await
        .context("recovering unfinished writes")?
    {
        tracing::info!("recovery: {line}");
    }
    // The cursor first, so nothing that changes while loading is missed.
    let cursor = follow::start_cursor(&app).await?;
    channels::ensure(&app).await?;
    follow::reload(&app).await?;
    Ok((app, cursor))
}

/// Reach VaultDB, waiting up to a minute for it to start (its unit may start alongside).
async fn connect(cfg: &Config) -> anyhow::Result<vaultdb::VaultDb> {
    let mut wait = std::time::Duration::from_millis(250);
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(60);
    loop {
        match vaultdb::VaultDb::connect(&cfg.vaultdb.url, cfg.token_source()).await {
            Ok(db) => return Ok(db),
            Err(e @ (vaultdb::Error::Unsent(_) | vaultdb::Error::Token(_)))
                if std::time::Instant::now() < deadline =>
            {
                tracing::info!("waiting for VaultDB at {}: {e}", cfg.vaultdb.url);
                tokio::time::sleep(wait).await;
                wait = (wait * 2).min(std::time::Duration::from_secs(5));
            }
            Err(e) => {
                return Err(anyhow::Error::new(e)
                    .context(format!("reaching VaultDB at {}", cfg.vaultdb.url)));
            }
        }
    }
}

/// The background tasks: following `changes`, expiring drafts, notifying devices.
pub fn spawn_background(app: &Shared, cursor: String) {
    tokio::spawn(follow::run(app.clone(), cursor));
    tokio::spawn(uploads::expire_drafts(app.clone()));
    tokio::spawn(tiles::trim_cache(app.clone()));
    tokio::spawn(snapshot::run(app.clone()));
    tokio::spawn(push::run(app.clone()));
    snapshot::update_all(app);
}

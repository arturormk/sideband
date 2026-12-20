//! `sideband serve --config sideband.toml`

use std::fs::{File, OpenOptions};
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use axum::extract::Request;
use axum::http::HeaderValue;
use axum::middleware::Next;
use axum::response::Response;
use clap::{Parser, Subcommand};
use sideband::config::{Config, DevConfig};

#[derive(Parser)]
#[command(version, about = "Sideband server")]
struct Cli {
    #[command(subcommand)]
    cmd: Cmd,
}

#[derive(Subcommand)]
enum Cmd {
    /// Serve on the configured Unix socket.
    Serve {
        #[arg(long, short)]
        config: PathBuf,
    },
    /// Check a configuration file and reach VaultDB, then exit.
    Check {
        #[arg(long, short)]
        config: PathBuf,
    },
    /// Copy Sideband's state to a new file, consistently, while the server runs.
    Backup {
        #[arg(long, short)]
        config: PathBuf,
        /// The file to write; it must not exist.
        #[arg(long)]
        to: PathBuf,
    },
    /// Rename a channel, with the server stopped: its folder, links to its files, the
    /// properties naming it, and Sideband's state. Run it again to finish one cut short.
    RenameChannel {
        #[arg(long, short)]
        config: PathBuf,
        /// The channel's name now.
        old: String,
        /// Its new name.
        new: String,
        /// Report what would change; change nothing.
        #[arg(long)]
        dry_run: bool,
        /// Move even if some links to the channel's files can't be rewritten exactly.
        #[arg(long)]
        allow_unfixed_links: bool,
    },
    /// Rename a participant's handle, with the server stopped: its profile (which keeps
    /// `renamed_from`), the files it names, the properties and wiki history lines naming it,
    /// and Sideband's state. Run it again to finish one cut short.
    RenameHandle {
        #[arg(long, short)]
        config: PathBuf,
        /// The handle now.
        old: String,
        /// The new handle.
        new: String,
        /// Report what would change; change nothing.
        #[arg(long)]
        dry_run: bool,
        /// Move even if some links to the files can't be rewritten exactly.
        #[arg(long)]
        allow_unfixed_links: bool,
    },
    /// Move attachments and earlier versions filed under channels (before D18) to
    /// `Attachments/` and `Versions/`, rewriting links to them; with the server stopped.
    /// Run it again to finish one cut short.
    Refile {
        #[arg(long, short)]
        config: PathBuf,
        /// Report what would change; change nothing.
        #[arg(long)]
        dry_run: bool,
        /// Move even if some links to the files can't be rewritten exactly.
        #[arg(long)]
        allow_unfixed_links: bool,
    },
}

#[tokio::main]
async fn main() -> anyhow::Result<()> {
    use std::io::IsTerminal;
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_ansi(std::io::stderr().is_terminal())
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "info,tower_http=warn".into()),
        )
        .init();
    match Cli::parse().cmd {
        Cmd::Check { config } => {
            let cfg = Config::load(&config)?;
            let db =
                sideband::vaultdb::VaultDb::connect(&cfg.vaultdb.url, cfg.token_source()).await?;
            println!(
                "configuration ok; VaultDB {} at {}",
                db.version, cfg.vaultdb.url
            );
            Ok(())
        }
        Cmd::Serve { config } => serve(Config::load(&config)?).await,
        Cmd::Backup { config, to } => {
            let cfg = Config::load(&config)?;
            sideband::state::State::backup(&cfg.server.state, &to)?;
            println!("{}", to.display());
            Ok(())
        }
        Cmd::RenameChannel {
            config,
            old,
            new,
            dry_run,
            allow_unfixed_links,
        } => {
            let cfg = Config::load(&config)?;
            // The server's lock: no Sideband may be running on this state.
            let _lock = lock_state(&cfg.server.state).map_err(|e| {
                e.context(
                    "stop the server before renaming a channel (systemctl stop sideband@PROJECT)",
                )
            })?;
            let opts = sideband::rename::Options {
                dry_run,
                allow_unfixed_links,
            };
            for line in sideband::rename::rename_channel(&cfg, &old, &new, opts).await? {
                println!("{line}");
            }
            Ok(())
        }
        Cmd::RenameHandle {
            config,
            old,
            new,
            dry_run,
            allow_unfixed_links,
        } => {
            let cfg = Config::load(&config)?;
            let _lock = lock_state(&cfg.server.state).map_err(|e| {
                e.context(
                    "stop the server before renaming a handle (systemctl stop sideband@PROJECT)",
                )
            })?;
            let opts = sideband::rename::Options {
                dry_run,
                allow_unfixed_links,
            };
            for line in sideband::rename_handle::rename_handle(&cfg, &old, &new, opts).await? {
                println!("{line}");
            }
            Ok(())
        }
        Cmd::Refile {
            config,
            dry_run,
            allow_unfixed_links,
        } => {
            let cfg = Config::load(&config)?;
            let _lock = lock_state(&cfg.server.state).map_err(|e| {
                e.context("stop the server before refiling (systemctl stop sideband@PROJECT)")
            })?;
            let opts = sideband::refile::Options {
                dry_run,
                allow_unfixed_links,
            };
            for line in sideband::refile::refile(&cfg, opts).await? {
                println!("{line}");
            }
            Ok(())
        }
    }
}

/// One Sideband per vault: an exclusive lock next to the state (PLAN.md §2.1).
fn lock_state(state: &Path) -> anyhow::Result<File> {
    let path = state.with_extension("lock");
    if let Some(d) = path.parent()
        && !d.as_os_str().is_empty()
    {
        std::fs::create_dir_all(d)?;
    }
    let f = OpenOptions::new()
        .create(true)
        .truncate(false)
        .write(true)
        .open(&path)
        .with_context(|| format!("opening {}", path.display()))?;
    if f.try_lock().is_err() {
        bail!(
            "another Sideband is running on this state ({} is locked)",
            path.display()
        );
    }
    Ok(f)
}

/// Bind the Unix socket LoginProxy connects to, replacing a stale one.
fn bind_socket(path: &Path, mode: u32) -> anyhow::Result<tokio::net::UnixListener> {
    if let Ok(meta) = std::fs::symlink_metadata(path) {
        use std::os::unix::fs::FileTypeExt;
        if !meta.file_type().is_socket() {
            bail!("{} exists and is not a socket", path.display());
        }
        if std::os::unix::net::UnixStream::connect(path).is_ok() {
            bail!("{} is in use by another server", path.display());
        }
        std::fs::remove_file(path)?;
    }
    let l = tokio::net::UnixListener::bind(path)
        .with_context(|| format!("binding {}", path.display()))?;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    Ok(l)
}

async fn serve(cfg: Config) -> anyhow::Result<()> {
    let _lock = lock_state(&cfg.server.state)?;
    let socket = cfg.server.socket.clone();
    let mode = cfg.socket_mode()?;
    let dev = cfg.dev.clone();
    let (app, cursor) = sideband::start(cfg).await?;
    sideband::spawn_background(&app, cursor);
    let router = sideband::api::router(app);

    let listener = bind_socket(&socket, mode)?;
    tracing::info!("serving on {} (mode {mode:o})", socket.display());
    let unix = axum::serve(listener, router.clone()).with_graceful_shutdown(shutdown());

    if let Some(d) = dev {
        tracing::warn!(
            "DEVELOPMENT listener on {}: every request there acts as {} ({})",
            d.listen,
            d.user_id,
            d.kind
        );
        let l = tokio::net::TcpListener::bind(&d.listen).await?;
        let dev_router = router.layer(axum::middleware::from_fn(move |req, next| {
            dev_identity(d.clone(), req, next)
        }));
        let tcp = axum::serve(l, dev_router).with_graceful_shutdown(shutdown());
        tokio::try_join!(async { unix.await }, async { tcp.await })?;
    } else {
        unix.await?;
    }
    let _ = std::fs::remove_file(&socket);
    tracing::info!("stopped");
    Ok(())
}

/// Development only: replace any identity headers with the configured identity, as
/// LoginProxy would.
async fn dev_identity(d: DevConfig, mut req: Request, next: Next) -> Response {
    let h = req.headers_mut();
    let names: Vec<_> = h
        .keys()
        .filter(|k| {
            let k = k.as_str();
            k.starts_with("x-auth-")
                || k.starts_with("x-session-")
                || k.starts_with("x-loginproxy-")
        })
        .cloned()
        .collect();
    for n in names {
        h.remove(n);
    }
    let path = req.uri().path().to_string();
    let h = req.headers_mut();
    if let Ok(v) = HeaderValue::from_str(&d.user_id) {
        h.insert("x-auth-user-id", v);
    }
    h.insert(
        "x-auth-session-id",
        HeaderValue::from_static("00000000-0000-4000-8000-000000000000"),
    );
    h.insert("x-auth-credential", HeaderValue::from_static("session"));
    if let Ok(v) = HeaderValue::from_str(&d.kind) {
        h.insert("x-auth-user-kind", v);
    }
    // Stand in for LoginProxy's endpoint handling.
    match path.as_str() {
        "/login" => {
            h.insert("x-auth-operation", HeaderValue::from_static("login"));
            h.insert("x-auth-result", HeaderValue::from_static("success"));
        }
        "/logout" => {
            h.insert("x-auth-operation", HeaderValue::from_static("logout"));
            h.insert("x-auth-result", HeaderValue::from_static("success"));
        }
        _ => {}
    }
    next.run(req).await
}

async fn shutdown() {
    let mut term =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate()).expect("SIGTERM");
    tokio::select! {
        _ = tokio::signal::ctrl_c() => {}
        _ = term.recv() => {}
    }
    tracing::info!("shutting down");
}

//! The server's configuration file (TOML). One server, one vault (D2).

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub vaultdb: VaultDbConfig,
    pub server: ServerConfig,
    #[serde(default)]
    pub limits: Limits,
    /// Channel maps (D23).
    #[serde(default)]
    pub maps: MapsConfig,
    /// Development only: also listen on loopback TCP, with every request given this identity.
    #[serde(default)]
    pub dev: Option<DevConfig>,
}

/// Where channel maps (`geo`, D23) get their tiles. Viewers' browsers fetch them directly, so
/// the tile server learns which places they look at.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MapsConfig {
    /// A tile URL with `{z}`, `{x}` and `{y}`; empty turns maps off. The page's CSP allows
    /// images from its origin.
    pub tiles: String,
    /// Shown on every map, as the tile server's terms ask.
    pub attribution: String,
    /// Where the attribution links to; empty for none.
    pub attribution_url: String,
    /// The tile server's highest zoom level (at most 19).
    pub max_zoom: u8,
}

impl Default for MapsConfig {
    fn default() -> Self {
        MapsConfig {
            tiles: "https://tile.openstreetmap.org/{z}/{x}/{y}.png".into(),
            attribution: "© OpenStreetMap contributors".into(),
            attribution_url: "https://www.openstreetmap.org/copyright".into(),
            max_zoom: 19,
        }
    }
}

impl MapsConfig {
    /// The tiles' origin (`https://tile.openstreetmap.org`), None when maps are off.
    pub fn origin(&self) -> Option<String> {
        if self.tiles.is_empty() {
            return None;
        }
        let u = url::Url::parse(&self.tiles).ok()?;
        Some(u.origin().ascii_serialization())
    }

    fn check(&self) -> anyhow::Result<()> {
        if self.max_zoom > 19 {
            bail!("[maps] max_zoom: at most 19");
        }
        if self.tiles.is_empty() {
            return Ok(());
        }
        let u = url::Url::parse(&self.tiles).context("[maps] tiles: a URL")?;
        if !matches!(u.scheme(), "https" | "http") || u.host_str().is_none() {
            bail!("[maps] tiles: an http(s) URL");
        }
        for p in ["{z}", "{x}", "{y}"] {
            if !self.tiles.contains(p) {
                bail!("[maps] tiles: needs {p}");
            }
        }
        let bad = |c: char| c.is_control() || c.is_whitespace() || "'\";\"".contains(c);
        if self.tiles.chars().any(bad) || self.tiles.contains("{s}") {
            bail!("[maps] tiles: one host (no {{s}}), no spaces or quotes");
        }
        if !self.attribution_url.is_empty() {
            let a = url::Url::parse(&self.attribution_url).context("[maps] attribution_url")?;
            if !matches!(a.scheme(), "https" | "http") {
                bail!("[maps] attribution_url: an http(s) URL");
            }
        }
        Ok(())
    }
}

/// Where VaultDB is and how to get its token (D5, PLAN.md §2.4).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct VaultDbConfig {
    pub url: String,
    /// The vault's `.vaultdb/server.token`, when Sideband runs as the vault's owner.
    pub token_file: Option<PathBuf>,
    /// Or a command that prints the token.
    pub token_command: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ServerConfig {
    /// The Unix socket LoginProxy connects to (D11). Its folder must be reachable only by
    /// Sideband and LoginProxy.
    pub socket: PathBuf,
    /// Permissions of the socket, in octal. Default 0660: owner and group.
    #[serde(default = "default_socket_mode")]
    pub socket_mode: String,
    /// Sideband's own SQLite state, outside the vault (§15.1).
    pub state: PathBuf,
    /// The built web client (`index.html`, `assets/`). Without it a placeholder page is served.
    pub web: Option<PathBuf>,
    /// Channels that must exist; created at startup when missing. Participants create
    /// others (D13); the vault's `Channels/*/_channel.md` are the list.
    #[serde(default = "default_channels")]
    pub channels: Vec<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct Limits {
    /// Posts per participant per minute (C25).
    pub posts_per_minute: u32,
    /// Scratchpad edits per participant per minute.
    pub scratchpad_edits_per_minute: u32,
    /// Hours a draft stays open before its uploaded files are deleted.
    pub draft_hours: u32,
    /// The largest post body, in bytes.
    pub max_body_bytes: usize,
    /// Channels created or changed (topic, description, archived) per participant per minute.
    pub channel_changes_per_minute: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            posts_per_minute: 20,
            scratchpad_edits_per_minute: 60,
            draft_hours: 24,
            max_body_bytes: 1 << 20,
            channel_changes_per_minute: 10,
        }
    }
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct DevConfig {
    /// Loopback only (`127.0.0.1:PORT`). Anyone on this computer who reaches it acts as `user_id`.
    pub listen: String,
    pub user_id: String,
    #[serde(default = "default_kind")]
    pub kind: String,
}

fn default_socket_mode() -> String {
    "0660".into()
}
fn default_channels() -> Vec<String> {
    vec!["general".into()]
}
fn default_kind() -> String {
    "person".into()
}

impl Config {
    pub fn load(path: &Path) -> anyhow::Result<Config> {
        let text =
            std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
        let cfg: Config =
            toml::from_str(&text).with_context(|| format!("parsing {}", path.display()))?;
        cfg.check()?;
        Ok(cfg)
    }

    pub fn check(&self) -> anyhow::Result<()> {
        match (&self.vaultdb.token_file, &self.vaultdb.token_command) {
            (Some(_), None) | (None, Some(_)) => {}
            _ => bail!("[vaultdb] needs exactly one of token_file and token_command"),
        }
        self.socket_mode()?;
        self.maps.check()?;
        if self.server.channels.is_empty() {
            bail!("[server] channels: at least one");
        }
        for c in &self.server.channels {
            crate::names::check_channel(c)?;
        }
        if let Some(d) = &self.dev {
            let addr: std::net::SocketAddr = d.listen.parse().context("[dev] listen")?;
            if !addr.ip().is_loopback() {
                bail!("[dev] listen must be a loopback address");
            }
            crate::identity::parse_uuid(&d.user_id).context("[dev] user_id")?;
            if !matches!(d.kind.as_str(), "person" | "service") {
                bail!("[dev] kind is person or service");
            }
        }
        Ok(())
    }

    pub fn socket_mode(&self) -> anyhow::Result<u32> {
        u32::from_str_radix(self.server.socket_mode.trim_start_matches("0o"), 8)
            .ok()
            .filter(|m| *m <= 0o777)
            .context("[server] socket_mode: octal, like \"0660\"")
    }

    pub fn token_source(&self) -> crate::vaultdb::TokenSource {
        match (&self.vaultdb.token_file, &self.vaultdb.token_command) {
            (Some(f), _) => crate::vaultdb::TokenSource::File(f.clone()),
            (_, Some(c)) => crate::vaultdb::TokenSource::Command(c.clone()),
            _ => unreachable!("checked"),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_example_configuration_parses() {
        let cfg: Config =
            toml::from_str(include_str!("../../deploy/sideband.toml.example")).unwrap();
        cfg.check().unwrap();
        assert_eq!(cfg.socket_mode().unwrap(), 0o660);
        assert!(cfg.dev.is_none());
        assert_eq!(
            cfg.maps.origin().as_deref(),
            Some("https://tile.openstreetmap.org")
        );
    }

    #[test]
    fn map_tiles_are_checked() {
        let t = |maps: &str| {
            let text = format!(
                "[vaultdb]\nurl = \"http://127.0.0.1:1\"\ntoken_file = \"t\"\n\
                 [server]\nsocket = \"s\"\nstate = \"st\"\n[maps]\n{maps}\n"
            );
            toml::from_str::<Config>(&text).unwrap()
        };
        let off = t("tiles = \"\"");
        assert!(off.check().is_ok());
        assert_eq!(off.maps.origin(), None);
        let own = t("tiles = \"http://127.0.0.1:8080/tiles/{z}/{x}/{y}.png\"");
        assert!(own.check().is_ok());
        assert_eq!(own.maps.origin().as_deref(), Some("http://127.0.0.1:8080"));
        for bad in [
            "tiles = \"https://tile.example/{z}/{x}.png\"",
            "tiles = \"https://{s}.tile.example/{z}/{x}/{y}.png\"",
            "tiles = \"ftp://tile.example/{z}/{x}/{y}.png\"",
            "tiles = \"https://tile.example/{z}/{x}/{y}.png; img-src *\"",
            "max_zoom = 22",
        ] {
            assert!(t(bad).check().is_err(), "{bad}");
        }
    }

    #[test]
    fn dev_listener_must_be_loopback() {
        let t = |listen: &str| {
            format!(
                "[vaultdb]\nurl = \"http://127.0.0.1:1\"\ntoken_file = \"t\"\n\
                 [server]\nsocket = \"s\"\nstate = \"st\"\n\
                 [dev]\nlisten = \"{listen}\"\nuser_id = \"11111111-1111-4111-8111-111111111111\"\n"
            )
        };
        let ok: Config = toml::from_str(&t("127.0.0.1:8822")).unwrap();
        assert!(ok.check().is_ok());
        let bad: Config = toml::from_str(&t("0.0.0.0:8822")).unwrap();
        assert!(bad.check().is_err());
    }
}

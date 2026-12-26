//! The server's configuration file (TOML). One server, one vault (D2).

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use serde::Deserialize;

use crate::identity::{Caller, Kind, parse_uuid};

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
    /// MCP for agents (spike 3).
    #[serde(default)]
    pub mcp: McpConfig,
    /// Push notifications to people's devices (D35).
    #[serde(default)]
    pub push: PushConfig,
    /// Development only: also listen on loopback TCP, with every request given this identity.
    #[serde(default)]
    pub dev: Option<DevConfig>,
}

/// Where channel maps (`geo`, D23) get their tiles. Sideband fetches and caches them
/// (`tiles`); browsers only ever ask Sideband.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct MapsConfig {
    /// The tile server's URL, with `{z}`, `{x}` and `{y}`; empty turns maps off.
    pub tiles: String,
    /// Shown on every map, as the tile server's terms ask.
    pub attribution: String,
    /// Where the attribution links to; empty for none.
    pub attribution_url: String,
    /// The tile server's highest zoom level (at most 19).
    pub max_zoom: u8,
    /// Where tiles are cached; by default `tiles/` beside the state file.
    pub cache: Option<PathBuf>,
    /// The cache's size, in MiB: the oldest tiles go past it.
    pub cache_mb: u64,
    /// The least time a tile is kept before it is asked for again, in days (longer when the
    /// tile server says so).
    pub min_days: u32,
    /// Where the tile server's operators can reach whoever runs this server (a URL or an email
    /// address), sent in the User-Agent. OpenStreetMap's tile policy asks for one. By default
    /// Sideband's home page.
    pub contact: String,
    /// Tiles fetched from the tile server per minute, for the whole server.
    pub upstream_per_minute: u32,
}

impl Default for MapsConfig {
    fn default() -> Self {
        MapsConfig {
            tiles: "https://tile.openstreetmap.org/{z}/{x}/{y}.png".into(),
            attribution: "© OpenStreetMap contributors".into(),
            attribution_url: "https://www.openstreetmap.org/copyright".into(),
            max_zoom: 19,
            cache: None,
            cache_mb: 512,
            min_days: 7,
            contact: "https://github.com/arturormk/sideband".into(),
            upstream_per_minute: 120,
        }
    }
}

impl MapsConfig {
    fn check(&self) -> anyhow::Result<()> {
        if self.max_zoom > 19 {
            bail!("[maps] max_zoom: at most 19");
        }
        let printable = |s: &str| s.bytes().all(|b| (0x20..0x7f).contains(&b));
        if self.contact.len() > 200
            || !printable(&self.contact)
            || self.contact.contains(['(', ')'])
        {
            bail!("[maps] contact: a URL or an email address (plain ASCII, no parentheses)");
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
        if self
            .tiles
            .chars()
            .any(|c| c.is_control() || c.is_whitespace())
            || self.tiles.contains("{s}")
        {
            bail!("[maps] tiles: one host (no {{s}}), no spaces");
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
    /// Administrators (D36), by LoginProxy user UUID: people who may delete anyone's posts and
    /// set the installed app's name and icon (D39), nothing more. Only here: nothing reached through Sideband or the vault can add one.
    #[serde(default)]
    pub admins: Vec<String>,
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
    /// Map tiles per participant per minute, cached or not (D23).
    pub tiles_per_minute: u32,
    /// Wiki pages saved, retitled or deleted per participant per minute (D26).
    pub wiki_edits_per_minute: u32,
    /// Read marks set per participant per minute (D27).
    pub reads_per_minute: u32,
}

impl Default for Limits {
    fn default() -> Self {
        Limits {
            posts_per_minute: 20,
            scratchpad_edits_per_minute: 60,
            draft_hours: 24,
            max_body_bytes: 1 << 20,
            channel_changes_per_minute: 10,
            tiles_per_minute: 600,
            wiki_edits_per_minute: 30,
            reads_per_minute: 120,
        }
    }
}

/// MCP for agents at `/mcp` (spike 3).
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct McpConfig {
    /// How long `wait_for_posts` waits when the agent doesn't say, in seconds.
    pub wait_seconds: u32,
    /// The longest `wait_for_posts` waits, whatever the agent asks.
    pub max_wait_seconds: u32,
    /// While waiting, a progress notification this often (seconds), to clients that ask for
    /// progress; 0: none.
    pub progress_seconds: u32,
    /// The most posts one `wait_for_posts` returns (`more` says when others wait).
    pub wait_limit: usize,
}

impl Default for McpConfig {
    fn default() -> Self {
        McpConfig {
            wait_seconds: 50,
            max_wait_seconds: 600,
            progress_seconds: 15,
            wait_limit: 20,
        }
    }
}

/// Web Push (D35): notifications of new posts, for the devices people turn them on for.
#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct PushConfig {
    pub enabled: bool,
    /// Where a push service's operators can reach whoever runs this server, sent with every
    /// message as RFC 8292 asks: an `https:` or `mailto:` URL.
    pub contact: String,
    /// How long to wait after a post before notifying, in seconds: who reads it meanwhile isn't
    /// notified, and posts that come together make one notification.
    pub delay_seconds: u32,
    /// A device is forgotten when Sideband hasn't been opened on it for this many days.
    pub keep_days: u32,
    /// The push services devices may name: a host, or `.domain` for every host under it.
    /// Sideband sends requests only there. For tests, also `http://127.0.0.1:PORT`.
    pub services: Vec<String>,
}

impl Default for PushConfig {
    fn default() -> Self {
        PushConfig {
            enabled: true,
            contact: "https://github.com/arturormk/sideband".into(),
            delay_seconds: 15,
            keep_days: 30,
            services: [
                "fcm.googleapis.com",         // Chrome, Edge on Android, Samsung Internet
                ".push.services.mozilla.com", // Firefox
                ".push.apple.com",            // Safari and iOS
                ".notify.windows.com",        // Edge on Windows
            ]
            .map(String::from)
            .to_vec(),
        }
    }
}

impl PushConfig {
    fn check(&self) -> anyhow::Result<()> {
        let u = url::Url::parse(&self.contact).context("[push] contact: a URL")?;
        if !matches!(u.scheme(), "https" | "mailto") || self.contact.len() > 200 {
            bail!("[push] contact: an https: or mailto: URL");
        }
        if self.keep_days == 0 {
            bail!("[push] keep_days: at least 1");
        }
        Ok(())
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
        self.push.check()?;
        if self.server.channels.is_empty() {
            bail!("[server] channels: at least one");
        }
        for c in &self.server.channels {
            crate::names::check_channel(c)?;
        }
        for a in &self.server.admins {
            parse_uuid(a)
                .with_context(|| format!("[server] admins: {a:?} (a LoginProxy user UUID)"))?;
        }
        if let Some(d) = &self.dev {
            let addr: std::net::SocketAddr = d.listen.parse().context("[dev] listen")?;
            if !addr.ip().is_loopback() {
                bail!("[dev] listen must be a loopback address");
            }
            parse_uuid(&d.user_id).context("[dev] user_id")?;
            if !matches!(d.kind.as_str(), "person" | "service") {
                bail!("[dev] kind is person or service");
            }
        }
        Ok(())
    }

    /// May `c` delete posts of others (D36)? People only: an agent's account listed by mistake
    /// gains nothing.
    pub fn is_admin(&self, c: &Caller) -> bool {
        c.kind == Kind::Person
            && self
                .server
                .admins
                .iter()
                .any(|a| parse_uuid(a).is_ok_and(|a| a == c.user_id))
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
            cfg.maps.tiles,
            "https://tile.openstreetmap.org/{z}/{x}/{y}.png"
        );
    }

    #[test]
    fn administrators_are_people_listed_by_uuid() {
        let t = |admins: &str| {
            let text = format!(
                "[vaultdb]\nurl = \"http://127.0.0.1:1\"\ntoken_file = \"t\"\n\
                 [server]\nsocket = \"s\"\nstate = \"st\"\n{admins}\n"
            );
            toml::from_str::<Config>(&text).unwrap()
        };
        let caller = |kind| Caller {
            user_id: "6f9619ff-8b86-d011-b42d-00c04fc964ff".into(),
            session_id: "1b4e28ba-2fa1-11d2-883f-0016d3cca427".into(),
            kind,
        };
        let none = t("");
        assert!(none.check().is_ok() && !none.is_admin(&caller(Kind::Person)));
        let one = t("admins = [\"6F9619FF-8B86-D011-B42D-00C04FC964FF\"]");
        assert!(one.check().is_ok());
        assert!(one.is_admin(&caller(Kind::Person)));
        assert!(!one.is_admin(&caller(Kind::Service)));
        assert!(t("admins = [\"arturo\"]").check().is_err());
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
        assert!(t("tiles = \"\"").check().is_ok());
        assert!(
            t("tiles = \"http://127.0.0.1:8080/tiles/{z}/{x}/{y}.png\"")
                .check()
                .is_ok()
        );
        assert!(
            t("contact = \"https://maps.example/contact\"")
                .check()
                .is_ok()
        );
        for bad in [
            "tiles = \"https://tile.example/{z}/{x}.png\"",
            "tiles = \"https://{s}.tile.example/{z}/{x}/{y}.png\"",
            "tiles = \"ftp://tile.example/{z}/{x}/{y}.png\"",
            "tiles = \"https://tile.example/{z}/{x}/{y}.png img-src\"",
            "max_zoom = 22",
            "contact = \"me (at) example\"",
            "contact = \"señora@example.com\"",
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

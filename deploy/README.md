# Deployment files

How to use them: [`docs/DEPLOYMENT.md`](../docs/DEPLOYMENT.md), for a server where NGINX and
LoginProxy already run. Each vault is an instance named after its project (`PROJECT` below,
`myproject` in the examples): one Sideband, one `vaultdb serve`, one backup timer.

| File | Installed as |
|---|---|
| `systemd/sideband@.service` | `/etc/systemd/system/`: Sideband for vault PROJECT on `/run/sideband/PROJECT/http.sock` |
| `systemd/sideband-vaultdb@.service` | `/etc/systemd/system/`: `vaultdb serve` for `/srv/sideband/PROJECT`, on loopback |
| `systemd/sideband-backup@.{service,timer}` | `/etc/systemd/system/`: nightly backups of PROJECT |
| `sideband.toml.example` | `/etc/sideband/PROJECT.toml`, with `myproject` and the port replaced |
| `sideband.env.example` | `/etc/sideband/PROJECT.env`: the vault's VaultDB port |
| `sideband-backup` | `/usr/local/bin/`: the backup the timer runs (`sideband-backup PROJECT`) |
| `sideband-purge` | `/usr/local/bin/`: removes the copies of a deleted attachment, a post deleted for good, scratchpad entries removed for good or a wiki page deleted for good from `.trash/`, VaultDB's thumbnails and the backups (`sideband-purge [--dry-run] PROJECT TARGET…`, a target being a post id, `CHANNEL/HANDLE` or `'CHANNEL/Wiki/PAGE'`; D19–D21, D26) |
| `loginproxy-sideband.yaml` | merged into `/etc/loginproxy/loginproxy.yaml`, once per vault |
| `nginx/sideband.conf` | its server block appended to `/etc/nginx/sites-available/DOMAIN` (the host name without its first label), as plain HTTP until `certbot --nginx` adds HTTPS |
| `check-chain` | not installed: run it from any computer against the site |
| `check-agents` | not installed: run it on the machine where agents run (`check-agents https://SITE [AGENT…]`): token files, one service account per token and per client and project, MCP, the clients' configuration, briefings ([`CONNECTING-AGENTS.md`](../docs/CONNECTING-AGENTS.md) §3, D28) |
| `admin-agents` | on the host, as a user who may `sudo -u loginproxy`: agents' service accounts and tokens, one per client and project (`new`, `list`, `renew`, `revoke-old`, `retire`), with checks; tokens go to a 0600 file, never to the screen ([`CONNECTING-AGENTS.md`](../docs/CONNECTING-AGENTS.md) §1) |
| `sideband-auth` | on the machine where agents run, in `~/.config/sideband/` (0700): gives each client the token of the project it works in, from `~/.config/sideband/projects` (Claude Code's `headersHelper`, Codex's `SIDEBAND_TOKEN`; [`CONNECTING-AGENTS.md`](../docs/CONNECTING-AGENTS.md) §1–2) |

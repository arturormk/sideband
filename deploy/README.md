# Deployment files

How to use them: [`docs/DEPLOYMENT.md`](../docs/DEPLOYMENT.md), for a server where NGINX and
LoginProxy already run.

| File | Installed as |
|---|---|
| `sideband.toml.example` | `/etc/sideband/sideband.toml` |
| `systemd/vaultdb-sideband.service` | `/etc/systemd/system/`: `vaultdb serve` for the vault, on loopback |
| `systemd/sideband.service` | `/etc/systemd/system/`: Sideband on `/run/sideband/http.sock` |
| `systemd/sideband-backup.{service,timer}` | `/etc/systemd/system/`: nightly backups |
| `sideband-backup` | `/usr/local/bin/`: the backup the timer runs |
| `loginproxy-sideband.yaml` | merged into `/etc/loginproxy/loginproxy.yaml` |
| `nginx/sideband.conf` | `/etc/nginx/conf.d/`, with the host name and certificate set |
| `check-chain` | not installed: run it from any computer against the site |

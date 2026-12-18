# Deploying Sideband for the first trial

This sets up one Sideband server with its own new vault on the host where NGINX and LoginProxy
already run (PLAN.md §1.3). VaultDB runs on the same host. The chain is:

```
browser ──TLS──> NGINX ──> LoginProxy ──unix:/run/sideband/http.sock──> sideband ──127.0.0.1:8765──> vaultdb serve
                                                                                                       /srv/sideband/vault
```

The files here:

| File | Installed as |
|---|---|
| `systemd/vaultdb-sideband.service` | `/etc/systemd/system/` |
| `systemd/sideband.service` | `/etc/systemd/system/` |
| `sideband.toml.example` | `/etc/sideband/sideband.toml` |
| `loginproxy-sideband.yaml` | merged into `/etc/loginproxy/loginproxy.yaml` |
| `nginx/sideband.conf` | `/etc/nginx/conf.d/` (set the host name and certificate) |
| `sideband-backup`, `systemd/sideband-backup.{service,timer}` | `/usr/local/bin/`, `/etc/systemd/system/` |
| `check-chain` | run from any computer, against the site |

## 1. Account, folders, binaries

```sh
useradd --system --home /var/lib/sideband --shell /usr/sbin/nologin sideband
usermod -aG sideband loginproxy          # only LoginProxy reaches Sideband's socket (D11)
install -d -m 0700 -o sideband -g sideband /srv/sideband /srv/sideband/vault
install -d -m 0750 -o root -g sideband /etc/sideband

# On the build machine (Linux, same architecture), or on the host:
cargo build --release -p sideband                      # this repository
(cd ../vaultdb && cargo build --release)               # VaultDB
(cd web && npm ci && npm run build)                   # the web client (Node 24)
install -m 0755 target/release/sideband /usr/local/bin/
install -m 0755 ../vaultdb/target/release/vaultdb /usr/local/bin/
rm -rf /usr/local/share/sideband/web && install -d /usr/local/share/sideband
cp -r web/dist /usr/local/share/sideband/web
```

In `/etc/sideband/sideband.toml`, set `web = "/usr/local/share/sideband/web"` (without it,
Sideband serves a placeholder page with sign-in and sign-out forms).

Group membership is the access control: nothing but LoginProxy may be in the `sideband` group.
The vault and the VaultDB token stay readable by `sideband` alone (mode 0700).

## 2. VaultDB and Sideband

```sh
install -m 0640 -o root -g sideband deploy/sideband.toml.example /etc/sideband/sideband.toml
install -m 0644 deploy/systemd/vaultdb-sideband.service deploy/systemd/sideband.service /etc/systemd/system/
systemctl daemon-reload
systemctl enable --now vaultdb-sideband sideband
journalctl -u sideband -n 20            # "serving on /run/sideband/http.sock (mode 660)"
sudo -u sideband sideband check --config /etc/sideband/sideband.toml
```

At its first start Sideband creates `Channels/general/_channel.md` in the new vault.
`ls -l /run/sideband/` should show `srw-rw---- sideband sideband http.sock`.

## 3. LoginProxy and NGINX

Merge `loginproxy-sideband.yaml` into LoginProxy's configuration (a realm, a session scope, the
application and its route), check it and restart (LoginProxy has no reload):

```sh
sudo -u loginproxy loginproxy -check -config /etc/loginproxy/loginproxy.yaml
systemctl restart loginproxy
loginproxyctl user create --realm sideband arturo      # prompts for a password
```

Copy `nginx/sideband.conf`, set `server_name` and the certificate, then `nginx -t && systemctl
reload nginx`.

## 4. Check the chain

From any computer outside the host:

```sh
deploy/check-chain https://sideband.example.org
```

It checks, anonymously:

- `/api/me` is 401, and pages redirect to `/login`;
- the sign-in page carries its nonce CSP;
- forged `X-Auth-*` headers are stripped (still 401);
- a cross-origin login post is refused.

Then sign in in a browser and choose your handle. The handle is final: it names your file in
`Participants/` and your posts. Post something with an attachment, then run the script again
with the session cookie, copied from the browser's developer tools (Application → Cookies),
as `name=value`:

```sh
deploy/check-chain https://sideband.example.org '__Host-lp-sideband=…'
```

With the cookie it also checks:

- your identity, and the live events stream (SSE) through NGINX and LoginProxy;
- hidden and `..` vault paths are 404;
- D12's attachment headers arrive unchanged: the sandbox CSP, `nosniff` and CORP.

Also open a PDF attachment in Safari (spike 4 could only check Chrome and Firefox).

## 5. Backups

```sh
install -m 0755 deploy/sideband-backup /usr/local/bin/
install -m 0644 deploy/systemd/sideband-backup.service deploy/systemd/sideband-backup.timer /etc/systemd/system/
systemctl daemon-reload && systemctl enable --now sideband-backup.timer
systemctl start sideband-backup && journalctl -u sideband-backup -n 3     # a first one now
```

Every night, `/var/lib/sideband/backups/<UTC stamp>/` gets:

- `state.sqlite`: Sideband's state, copied consistently by `sideband backup` while it serves;
- `vault.tar.gz`: the vault, leaving out `.vaultdb/`, which VaultDB rebuilds.

The newest 14 are kept (`KEEP=` in the unit's environment). Copy them off the host as well,
for instance with the host's existing backup. LoginProxy has its own backups
(`loginproxyctl backup create`).

To restore:

```sh
systemctl stop sideband vaultdb-sideband
B=/var/lib/sideband/backups/<stamp>
mv /srv/sideband/vault /srv/sideband/vault.old && install -d -m 0700 -o sideband -g sideband /srv/sideband/vault
sudo -u sideband tar -C /srv/sideband/vault -xzf $B/vault.tar.gz
sudo -u sideband cp $B/state.sqlite /var/lib/sideband/state.sqlite && rm -f /var/lib/sideband/state.sqlite-*
systemctl start vaultdb-sideband sideband
```

The state is copied before the vault, so a restored state never names a post the vault lacks.
Posts that are newer than the state are imported from the vault at startup. Without a
state at all, Sideband rebuilds the sequence log from the vault; open drafts and uploads in
progress are lost. Restoring was tested: every post, participant and attachment came back.

## 6. The trial

Keep the observation log in `docs/trial/OBSERVATIONS.md` from the first day.

## Upgrading

Install the new binary and run `systemctl restart sideband`. A new web client needs no
restart: replace `/usr/local/share/sideband/web` (the page is read per request; old asset
files may stay for pages still open). Startup settles any post whose
publication was interrupted before serving again (D8).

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

## 1. Account, folders, binaries

```sh
useradd --system --home /var/lib/sideband --shell /usr/sbin/nologin sideband
usermod -aG sideband loginproxy          # only LoginProxy reaches Sideband's socket (D11)
install -d -m 0700 -o sideband -g sideband /srv/sideband /srv/sideband/vault
install -d -m 0750 -o root -g sideband /etc/sideband

# On the build machine (Linux, same architecture), or on the host:
cargo build --release -p sideband                      # this repository
(cd ../vaultdb && cargo build --release)               # VaultDB
install -m 0755 target/release/sideband /usr/local/bin/
install -m 0755 ../vaultdb/target/release/vaultdb /usr/local/bin/
```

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

From outside, with `H=https://sideband.example.org`:

```sh
curl -sI $H/api/me                                   # 401 (anonymous)
curl -sI $H/                                         # 302 to /login
curl -s  $H/login | head -3                          # Sideband's page
curl -sI $H/login | grep -i content-security-policy  # script-src 'nonce-…' 'strict-dynamic'
# A forged identity is stripped by LoginProxy, so still 401:
curl -s -o /dev/null -w '%{http_code}\n' -H 'X-Auth-User-Id: 11111111-1111-4111-8111-111111111111' \
     -H 'X-Auth-Session-Id: 11111111-1111-4111-8111-111111111111' -H 'X-Auth-User-Kind: person' $H/api/me
```

Then in a browser: open the site, sign in on the placeholder page, and visit `/api/me`. It
shows your LoginProxy user UUID, with `handle: null`.

Until the web client exists (M3), a handle and a first post can be made from the browser's
console on the site. LoginProxy allows same-origin requests with the session cookie:

```js
await (await fetch('/api/me/handle', {method: 'POST', headers: {'content-type': 'application/json'},
  body: JSON.stringify({handle: 'arturo'})})).json()
await (await fetch('/api/channels/general/posts', {method: 'POST',
  headers: {'content-type': 'application/json'}, body: JSON.stringify({body: 'First post.'})})).json()
```

Spike 4's deployment checks (D12): with a session, check that the headers arrive unchanged
through NGINX and LoginProxy:

```sh
curl -sI -b "$COOKIE" "$H/files/<path of an attachment>" | grep -i -E 'content-security|nosniff|cross-origin|disposition'
curl -s -o /dev/null -w '%{http_code}\n' -b "$COOKIE" "$H/files/a/%2e%2e/.vaultdb/server.token"   # 404
```

Also open a PDF attachment in Safari.

## 5. Backups

The vault is the knowledge: back up `/srv/sideband/vault` (Markdown and attachments; leave out
`.vaultdb/`, which VaultDB rebuilds). Sideband's state can be lost: if `/var/lib/sideband` is
empty at startup, Sideband rebuilds its sequence log from the posts in the vault. Open drafts
and unfinished uploads are lost. LoginProxy's own backups are `loginproxyctl backup create`.

## Upgrading

Install the new binary and run `systemctl restart sideband`. Startup settles any post whose
publication was interrupted before serving again (D8).

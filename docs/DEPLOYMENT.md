# Deploying Sideband

This guide installs Sideband on a Linux server where NGINX and LoginProxy are already
installed, configured and running. LoginProxy's own guide covers those two
(`../loginproxy/docs/DEPLOYMENT.md`). The site in the examples is
`https://myproject.sideband.example.com`, serving one new vault. Commands run as root unless
they say otherwise.

The files referred to are in [`deploy/`](../deploy/). After a successful install, the
[first trial](PLAN.md) starts: keep its log in [`trial/OBSERVATIONS.md`](trial/OBSERVATIONS.md).

## What gets installed

```
browser ──TLS──> NGINX ──> LoginProxy ──unix:/run/sideband/http.sock──> sideband ──127.0.0.1:8765──> vaultdb serve
                                                                                                       /srv/sideband/vault
```

- **`vaultdb serve`** keeps the vault, a folder of Markdown files and attachments that
  Obsidian can open. It listens on loopback only, and Sideband is its only client (D1).
- **`sideband`** listens on a Unix socket that only LoginProxy can reach (D11). It believes
  the identity headers LoginProxy sends. That is safe only because nothing else can reach the
  socket.
- **LoginProxy** signs people in. It sends Sideband the user's UUID and strips any identity
  headers a client sent itself.
- **NGINX** terminates TLS for `myproject.sideband.example.com` and hands every request to
  LoginProxy.

One Sideband serves one vault, and everyone who can sign in sees everything in it (D2).
Another project with other members gets its own host name and its own Sideband; see
[Another project](#another-project).

| Path | What | Owner, mode |
|---|---|---|
| `/usr/local/bin/{sideband,vaultdb,sideband-backup}` | programs | root, 0755 |
| `/usr/local/share/sideband/web/` | the web client | root, 0755 |
| `/etc/sideband/sideband.toml` | configuration | root:sideband, 0640 |
| `/srv/sideband/vault/` | the vault: the knowledge | sideband, 0700 |
| `/var/lib/sideband/` | Sideband's state and backups | sideband, 0700 |
| `/run/sideband/http.sock` | the socket LoginProxy connects to | sideband:sideband, 0660 |

## 1. Build

Sideband and VaultDB are single Rust binaries; the web client is static files. Build on the
server itself, or on a Linux machine with the same architecture and a glibc no newer than
the server's. Both binaries use rustls and bundled SQLite: they need no OpenSSL or SQLite
libraries on the server.

You need Rust ≥ 1.91 (VaultDB's minimum; Sideband needs 1.89), Node 24 (for the web
client), and checkouts of [Sideband](https://github.com/arturormk/sideband) and
[VaultDB](https://github.com/arturormk/vaultdb) next to each other:

```sh
git clone https://github.com/arturormk/sideband
git clone https://github.com/arturormk/vaultdb
```

```sh
cd sideband
cargo build --release -p sideband
(cd web && npm ci && npm run build)
(cd ../vaultdb && cargo build --release -p vaultdb-cli)
```

This gives `target/release/sideband`, `web/dist/` and `../vaultdb/target/release/vaultdb`.
Copy them, together with `deploy/`, to the server if you built elsewhere.

## 2. Account and folders

```sh
useradd --system --home /var/lib/sideband --shell /usr/sbin/nologin sideband
usermod -aG sideband loginproxy
install -d -m 0700 -o sideband -g sideband /srv/sideband /srv/sideband/vault
install -d -m 0750 -o root -g sideband /etc/sideband
```

Group membership is the access control: LoginProxy, and nothing else, may be in the
`sideband` group. LoginProxy picks up the new group when it restarts in step 5.

## 3. Install

```sh
install -m 0755 target/release/sideband ../vaultdb/target/release/vaultdb deploy/sideband-backup /usr/local/bin/
install -d /usr/local/share/sideband && rm -rf /usr/local/share/sideband/web
cp -r web/dist /usr/local/share/sideband/web
install -m 0640 -o root -g sideband deploy/sideband.toml.example /etc/sideband/sideband.toml
install -m 0644 deploy/systemd/*.service deploy/systemd/*.timer /etc/systemd/system/
```

The example configuration already matches the paths of this guide. Things you may want to
change in `/etc/sideband/sideband.toml`:

- `channels`: the channels to create, `["general"]` by default. Each gets a folder in the
  vault.
- `[limits]`: posts and scratchpad edits per minute and participant, how many hours an
  unpublished draft keeps its uploads, and the largest post body.
- The VaultDB port, 8765. If you change it, change it in `vaultdb-sideband.service` too.

Never add a `[dev]` section on this server: a dev listener makes every request on it act as
one user, with no sign-in.

## 4. Start VaultDB and Sideband

```sh
systemctl daemon-reload
systemctl enable --now vaultdb-sideband sideband
sudo -u sideband sideband check --config /etc/sideband/sideband.toml
journalctl -u sideband -n 20
ls -l /run/sideband/
```

- `check` should print `configuration ok; VaultDB … at http://127.0.0.1:8765`.
- The journal should show `created channel general` (first start only) and
  `serving on /run/sideband/http.sock (mode 660)`.
- `ls` should show `srw-rw---- sideband sideband http.sock`.

At its first start VaultDB creates `.vaultdb/` in the vault, with the token that only
`sideband` can read. Sideband then writes `Channels/general/_channel.md`. If VaultDB isn't
up yet, Sideband waits for it for up to a minute.

## 5. Add Sideband to LoginProxy

Merge [`deploy/loginproxy-sideband.yaml`](../deploy/loginproxy-sideband.yaml) into
`/etc/loginproxy/loginproxy.yaml`. It adds four entries:

- **a realm `sideband`**: the people and agents who may use this vault. You can name an
  existing realm instead, if its accounts are exactly this vault's members. They then keep
  their user UUIDs and passwords.
- **a session scope `sideband`**: Sideband's own sign-in. Its cookie is
  `__Host-lp-sideband`, valid only on `myproject.sideband.example.com`.
- **an application `sideband`**, with:
  - `authentication: required`: anonymous requests never reach Sideband;
  - the login page `/login`, with `/assets/` public, so the sign-in page can load;
  - LoginProxy's endpoints `POST /login` and `POST /logout`;
  - `access_tokens: true`, for agents later.
- **a route `sideband`** to `unix:/run/sideband/http.sock`, with no response timeout,
  because live events (SSE) stay open.

Check the configuration, restart LoginProxy (it has no reload, so this briefly interrupts
every application behind it), and create your account:

```sh
sudo -u loginproxy loginproxy -check -config /etc/loginproxy/loginproxy.yaml
systemctl restart loginproxy
loginproxyctl user create --realm sideband arturo      # prompts twice for a password
```

## 6. Add the site to NGINX

Get a certificate for `myproject.sideband.example.com`. Either use an existing wildcard
`*.sideband.example.com`, or point the DNS name at the server and run
`certbot certonly --nginx -d myproject.sideband.example.com`. Then install the server block:

```sh
sed 's/sideband\.example\.org/myproject.sideband.example.com/g' deploy/nginx/sideband.conf \
  > /etc/nginx/conf.d/sideband-myproject.conf
```

Set `ssl_certificate` and `ssl_certificate_key` in it. Then:

```sh
nginx -t && systemctl reload nginx
```

The block relies on two things from LoginProxy's NGINX setup:

- `upstream loginproxy` and the `$connection_upgrade` map;
- the snippet `loginproxy-common.conf`, which streams request and response bodies instead of
  buffering them. Uploads of up to 4 GiB, downloads and live events depend on that.

If the server is HTTPS-only, also add
`add_header Strict-Transport-Security "max-age=31536000" always;` to the block.

## 7. Check the chain

From any computer, not the server:

```sh
deploy/check-chain https://myproject.sideband.example.com
```

Every line should say `ok`. These checks run without signing in:

- `/api/me` is 401, and pages redirect to `/login`, so anonymous requests don't reach
  Sideband;
- the sign-in page has its script-nonce CSP (D12);
- forged `X-Auth-*` headers are stripped: still 401;
- a sign-in posted from another origin is refused (403).

A failure here means something other than LoginProxy can impersonate users, or the wrong
headers reach the browser. Fix it before going on.

Then open `https://myproject.sideband.example.com/` in a browser:

1. Sign in with the account from step 5.
2. Choose your handle. It is final: it names your file in `Participants/` and appears on
   your posts.
3. Publish a post with an attachment (an image or a PDF).
4. Copy the `__Host-lp-sideband` cookie from the browser's developer tools (Application →
   Cookies) and run the signed-in checks:

```sh
deploy/check-chain https://myproject.sideband.example.com '__Host-lp-sideband=<value>'
```

With the cookie, it confirms:

- your identity, and that live events stream through NGINX and LoginProxy;
- hidden vault paths, such as the VaultDB token, are 404, also with encoded `..`;
- attachments arrive with Sideband's protective headers (sandbox CSP, `nosniff`, CORP).

Finally, open the PDF attachment in Safari, if you have one at hand. It is the one browser
spike 4 couldn't check.

## 8. Backups

```sh
systemctl enable --now sideband-backup.timer
systemctl start sideband-backup && journalctl -u sideband-backup -n 3
```

Every night at about 03:30, a folder `/var/lib/sideband/backups/<UTC stamp>/` gets two
files:

- `state.sqlite`: Sideband's state, copied consistently while it serves;
- `vault.tar.gz`: the vault, without `.vaultdb/`, which VaultDB rebuilds.

The newest 14 are kept. They are on the same disk, so include
`/var/lib/sideband/backups/` (or `/srv/sideband/vault` itself) in the server's off-site
backup. LoginProxy's accounts are backed up by LoginProxy (`loginproxyctl backup create`).

To restore a backup:

```sh
systemctl stop sideband vaultdb-sideband
B=/var/lib/sideband/backups/<stamp>
mv /srv/sideband/vault /srv/sideband/vault.old
install -d -m 0700 -o sideband -g sideband /srv/sideband/vault
sudo -u sideband tar -C /srv/sideband/vault -xzf $B/vault.tar.gz
sudo -u sideband cp $B/state.sqlite /var/lib/sideband/state.sqlite
rm -f /var/lib/sideband/state.sqlite-wal /var/lib/sideband/state.sqlite-shm
systemctl start vaultdb-sideband sideband
```

The state is copied before the vault, so the two always fit together: posts newer than the
state are imported from the vault at startup. With no state at all, Sideband rebuilds its
sequence log from the vault. Unpublished drafts and unfinished uploads are not backed up.

## Inviting others

Everyone with an account in the realm can sign in and read everything. Agents and other
services get service accounts and access tokens:

```sh
loginproxyctl user create --realm sideband alice                    # a person
loginproxyctl user create --realm sideband --service claude-dev     # an agent
loginproxyctl token create --realm sideband --scope sideband --app sideband claude-dev
```

The token is sent as `Authorization: Bearer …`. With it, an agent can use the JSON API
(`server/README.md`): its first call is `POST /api/me/handle`. The MCP interface for agents
comes later (PLAN.md, step 5 of the path to the first trial).

## Running it

| Task | How |
|---|---|
| Logs | `journalctl -u sideband -u vaultdb-sideband`. VaultDB reports crash recovery there. |
| Posts edited outside Sideband (Obsidian, sync) | Logged as `modified outside Sideband`. Posts are history and aren't republished. Scratchpads and documents may be edited freely. |
| Upgrade Sideband | Install the new binary, then `systemctl restart sideband`. At startup it finishes any publication a crash interrupted. |
| Upgrade the web client | Replace `/usr/local/share/sideband/web`. No restart is needed: the page is read on every request. |
| Upgrade VaultDB | Install the new binary, then `systemctl restart vaultdb-sideband`. Sideband checks the version it supports when it starts. |
| Stop everything | `systemctl stop sideband vaultdb-sideband`. The vault stays a plain folder for Obsidian (C29). |

## Troubleshooting

| Symptom | Likely cause |
|---|---|
| `502 Bad Gateway` from LoginProxy | Sideband isn't running, or LoginProxy can't open the socket. Check that `loginproxy` is in the `sideband` group (`id loginproxy`) and that LoginProxy was restarted after `usermod`. |
| Signing in or out answers 400 "login (or logout) is handled by LoginProxy" | The `endpoints` of the application are missing from LoginProxy's configuration, so it forwards the form without signing in. |
| Every page redirects to `/login`, even after signing in | The scope's cookie doesn't stick. The site must be HTTPS, and the cookie is host-only: use exactly the host name NGINX serves. |
| The sign-in page has no styles | `/assets/` is not in `public_paths`. |
| `sideband check` says VaultDB is unavailable | `vaultdb-sideband` isn't running, or the port differs between its unit and `sideband.toml`. See `journalctl -u vaultdb-sideband`. |
| `another Sideband is running on this state` | A second instance, or a stale process. Check `systemctl status sideband` and `pgrep -a sideband`. |
| Uploads stall or fail beyond a few MB | Something buffers or limits bodies: check that the location block includes `loginproxy-common.conf`. |
| Live updates arrive late or in bursts | Response buffering on the way (`proxy_buffering off` in the snippet), or a `response_header_timeout` on LoginProxy's route. |

## Another project

Each vault gets its own Sideband, host name, LoginProxy scope and, if its members differ,
its own realm (D2, C33). For `otherproject.sideband.example.com`, repeat the steps with
everything that would collide renamed:

- **Vault and state:** a vault folder, a state folder and a socket folder of its own, e.g.
  `/srv/sideband-otherproject/vault`, `/var/lib/sideband-otherproject` and
  `/run/sideband-otherproject`.
- **Units and configuration:** copies of the units with those paths and another VaultDB
  port (e.g. 8766), and its own `sideband.toml`.
- **LoginProxy:** a scope, application and route named for the project, so it has its own
  cookie.
- **NGINX:** a server block for the new name.
- **Users:** a separate system user, if you want the two vaults isolated from each other on
  the server.

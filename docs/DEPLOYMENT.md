# Deploying Sideband

This guide is for administrators installing Sideband on a Linux server where NGINX and
LoginProxy are already installed and running, as LoginProxy's own guide describes
(`../loginproxy/docs/DEPLOYMENT.md`; the same scheme is used here). It installs the programs
once, then adds one vault, `myproject`, at `https://myproject.sideband.example.com`. Each
further vault is the same short procedure with another name ([Adding a vault](#adding-a-vault)).
Commands run as root unless they say otherwise.

[`quickstart.sh`](../quickstart.sh) runs these steps from the checkout, asking before each
change: `./quickstart.sh install` (steps 1–2), then `./quickstart.sh new-service
myproject.sideband.example.com 8765` for each vault (steps 3–8; it prints the certbot command
of step 6 and the checks of step 7, to run from another computer). `./quickstart.sh remove-service
myproject.sideband.example.com` retires a vault (see [Running it](#running-it)). To update an
installation, run `./quickstart.sh install --yes` again: it rebuilds and reinstalls without asking,
still showing each change, keeping what it replaces, and restarting the running vaults when their
programs changed; it doesn't undo permissions you changed on purpose. This guide explains what it does.

The files referred to are in [`deploy/`](../deploy/). After a successful install, the
[first trial](PLAN.md) starts: keep its log in [`trial/OBSERVATIONS.md`](trial/OBSERVATIONS.md).

## The arrangement

```
client ──TLS──> NGINX ──unix──> LoginProxy ──unix──> sideband@myproject ──127.0.0.1:8765──> sideband-vaultdb@myproject
                 │                  │                    │                                      │
                 │ route            │ signs in, strips   │ believes X-Auth-User-Id;             │ the vault:
                 │ sideband-        │ and sets identity  │ the only VaultDB client,             │ /srv/sideband/myproject
                 │ myproject        │ headers            │ with VaultDB's token                 │
```

- **NGINX** terminates TLS for `myproject.sideband.example.com` and sets the route
  `sideband-myproject` (`X-Gateway-Route`), overwriting whatever the client sent.
- **LoginProxy** signs people and agents in, strips any identity headers a client sent, and
  sends Sideband the user's UUID.
- **`sideband@myproject`** listens on `/run/sideband/myproject/http.sock`, which only
  LoginProxy can reach (D11). It believes the identity headers it receives; that is safe only
  because nothing else can reach the socket.
- **`sideband-vaultdb@myproject`** (`vaultdb serve`) keeps the vault, a folder of Markdown
  files and attachments that Obsidian can open. It listens on loopback, and Sideband is its
  only client (D1). See [VaultDB in this arrangement](#vaultdb-in-this-arrangement).

Every hop that trusts the previous one must be unreachable by anyone else. That is the whole
security model, as in LoginProxy's guide: check it on every server.

One Sideband serves one vault, and everyone who can sign in sees everything in it (D2). A
vault is a collaboration project: its own members, channels, posts and files. Several vaults
run side by side as instances of the same systemd templates, under the same `sideband` user.

## Users, groups and sockets

| Account | Member of | Owns |
|---|---|---|
| `loginproxy` | `sideband` | LoginProxy's, as in its guide |
| `www-data` / `nginx` | `loginproxy` | nothing that matters here |
| `sideband` | — | `/srv/sideband` (0700), `/var/lib/sideband` (0700), `/run/sideband/<project>` (0750) with `http.sock` (0660) |

```sh
useradd --system --home /var/lib/sideband --shell /usr/sbin/nologin sideband
usermod -aG sideband loginproxy          # LoginProxy reaches Sideband, nobody else does
```

Group membership is the access control: add only LoginProxy to the `sideband` group. Restart
LoginProxy after changing its groups (step 5 does). One `sideband` user serves every vault;
see [Isolation between vaults](#isolation-between-vaults) for what that means.

## Names and paths

Everything belonging to one vault is named after its project name, which must be lowercase
letters, digits and `-` (`myproject` below). Choose it once: it names folders, units,
LoginProxy entries and the cookie.

| What | For `myproject` |
|---|---|
| Vault (the knowledge) | `/srv/sideband/myproject/` (sideband, 0700) |
| Sideband's state and backups | `/var/lib/sideband/myproject/` (sideband, 0700) |
| Socket LoginProxy connects to | `/run/sideband/myproject/http.sock` (sideband:sideband, 0660) |
| Configuration | `/etc/sideband/myproject.toml`, `/etc/sideband/myproject.env` (root:sideband, 0640) |
| VaultDB port, on 127.0.0.1 | `8765` (one per vault: 8766, 8767, …) |
| Units | `sideband@myproject`, `sideband-vaultdb@myproject`, `sideband-backup@myproject.timer` |
| LoginProxy | realm `myproject`; scope, application and route `sideband-myproject` |
| Cookie | `__Host-lp-sideband-myproject` |
| NGINX | a server block for `myproject.sideband.example.com` in `/etc/nginx/sites-available/sideband.example.com` (the host name without its first label: one file for every vault under that domain) |

Shared by every vault:

| Path | What | Owner, mode |
|---|---|---|
| `/usr/local/bin/{sideband,sideband-backup,sideband-purge}` | programs | root, 0755 |
| `/usr/bin/vaultdb` (package) or `/usr/local/bin/vaultdb` (from source) | VaultDB | root, 0755 |
| `/usr/local/share/sideband/web/` | the web client | root, 0755 |
| `/etc/sideband/` | configuration of every vault | root:sideband, 0750 |
| `/etc/systemd/system/{sideband@,sideband-vaultdb@,sideband-backup@}.*` | unit templates | root, 0644 |

## Installing

### 1. Build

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
cd sideband
cargo build --release -p sideband
(cd web && npm ci && npm run build)
(cd ../vaultdb && cargo build --release -p vaultdb-cli)
```

This gives `target/release/sideband`, `web/dist/` and `../vaultdb/target/release/vaultdb`.
Sideband needs VaultDB **1.1.0-rc1 or later** within 1.x (`vaultdb --version`): it refuses to
start with an older one, which lacks relative wiki links and leaves deleted text in its index.
Copy them, together with `deploy/`, to the server if you built elsewhere.

Instead of building VaultDB, you can install its package: VaultDB 1.1.0 and later publish
`.deb` and `.rpm` packages for x86_64 and arm64 (glibc 2.34 or newer: Debian 12, Ubuntu 22.04,
RHEL 9, Fedora) on its [releases page](https://github.com/arturormk/vaultdb/releases). Check
them against the release's `SHA256SUMS`. They install `/usr/bin/vaultdb` and nothing else
that Sideband uses (no unit, user or vault). Skip the VaultDB build line above, and leave
`vaultdb` out of the `install` command below.

### 2. Install the programs and templates

Once per server, after creating the `sideband` user (above):

```sh
install -m 0755 target/release/sideband deploy/sideband-backup deploy/sideband-purge /usr/local/bin/
install -m 0755 ../vaultdb/target/release/vaultdb /usr/local/bin/   # unless installed from its package
install -d /usr/local/share/sideband && rm -rf /usr/local/share/sideband/web
cp -r web/dist /usr/local/share/sideband/web
chmod -R u=rwX,go=rX /usr/local/share/sideband/web   # readable whatever your umask
install -d -m 0750 -o root -g sideband /etc/sideband
install -d -m 0700 -o sideband -g sideband /srv/sideband /var/lib/sideband
install -m 0644 deploy/systemd/*@.service deploy/systemd/*@.timer /etc/systemd/system/
systemctl daemon-reload
```

The templates take the project name as their instance (`%i`), and derive every path from it.
`sideband-vaultdb@` runs `vaultdb` by bare name, which systemd finds in `/usr/local/bin` first
and then in `/usr/bin`, so one unit serves both ways of installing VaultDB. Keep only one copy:
when you switch to the package, remove `/usr/local/bin/vaultdb`, or the older binary there
still wins (Sideband's version check at startup refuses one older than it needs).
systemd creates `/run/sideband/<project>` and `/var/lib/sideband/<project>` with the right
modes when an instance starts.

## Adding a vault

Steps 3–8 add one vault. For the first one, `myproject`; for each further vault, repeat them
with its own name, host name and VaultDB port. Nothing of another vault changes, except that
LoginProxy restarts.

### 3. Configuration and vault folder

```sh
P=myproject PORT=8765
install -d -m 0700 -o sideband -g sideband /srv/sideband/$P
sed "s/myproject/$P/g; s/8765/$PORT/" deploy/sideband.toml.example \
  | install -m 0640 -o root -g sideband /dev/stdin /etc/sideband/$P.toml
sed "s/8765/$PORT/" deploy/sideband.env.example \
  | install -m 0640 -o root -g sideband /dev/stdin /etc/sideband/$P.env
```

The port must differ from every other vault's, and appears in both files: as
`VAULTDB_PORT` in `<project>.env` (for VaultDB) and in `[vaultdb] url` of `<project>.toml`
(for Sideband). Things you may want to change in `<project>.toml`:

- `channels`: the channels to create at startup when missing, `["general"]` by default,
  listed first. Each gets a folder in the vault. Participants make more channels in the web
  client (the + next to "Channels") or with `POST /api/channels`, with no restart; a channel
  is archived rather than deleted. Removing a name from this list doesn't remove the
  channel.
- `[limits]`: posts, scratchpad edits and channel changes per minute and participant, how
  many hours an unpublished draft keeps its uploads, and the largest post body.
- `[maps]`: where channel maps get their tiles (D23), OpenStreetMap's by default. Sideband
  fetches them and caches them (`cache`, by default `tiles/` beside the state file, at most
  `cache_mb`); browsers only ask Sideband, so the tile server never sees viewers. **Set
  `contact`** to a URL or email address where the tile server's operators can reach you:
  OpenStreetMap's tile usage policy asks for an identifiable client, and blocks ones it can't
  identify; by default it is Sideband's home page. Set `tiles` to another tile server (one host, `{z}`, `{x}`, `{y}`) or to `""` to
  turn maps off. The cache may be deleted at any time (with the server stopped, or not):
  tiles are fetched again. Each channel's map is also kept in the vault as a picture,
  `Channels/<name>/map.png` (600 × 600, with the attribution), drawn again when its view
  changes, so maps can be seen in Obsidian and offline.

Never add a `[dev]` section on this server: a dev listener makes every request on it act as
one user, with no sign-in.

### 4. Start VaultDB and Sideband

```sh
systemctl enable --now sideband-vaultdb@$P sideband@$P
sudo -u sideband sideband check --config /etc/sideband/$P.toml
journalctl -u sideband@$P -n 20
ls -l /run/sideband/$P/
```

- `check` should print `configuration ok; VaultDB … at http://127.0.0.1:8765`.
- The journal should show `created channel general` (first start only) and
  `serving on /run/sideband/myproject/http.sock (mode 660)`.
- `ls` should show `srw-rw---- sideband sideband http.sock`.

At its first start VaultDB creates `.vaultdb/` in the vault, with the token that only
`sideband` can read. Sideband then writes `Channels/general/_channel.md`. If VaultDB isn't
up yet, Sideband waits for it for up to a minute.

### 5. Add the vault to LoginProxy

Merge [`deploy/loginproxy-sideband.yaml`](../deploy/loginproxy-sideband.yaml) into
`/etc/loginproxy/loginproxy.yaml`, with `myproject` replaced by the project name. It adds
four entries:

- **a realm `myproject`**: the people and agents who may use this vault. You can name an
  existing realm instead, if its accounts are exactly this vault's members; they then keep
  their user UUIDs and passwords (see [Who can reach what](#who-can-reach-what)).
- **a session scope `sideband-myproject`**: this vault's sign-in. Its cookie is
  `__Host-lp-sideband-myproject`, valid only on `myproject.sideband.example.com`.
- **an application `sideband-myproject`**, with:
  - `authentication: required`: anonymous requests never reach Sideband;
  - the login page `/login`, with `/assets/` public, so the sign-in page can load;
  - LoginProxy's endpoints `POST /login` and `POST /logout`;
  - `access_tokens: true`, for agents.
- **a route `sideband-myproject`** to `unix:/run/sideband/myproject/http.sock`, with no
  response timeout, because live events (SSE) stay open.

Check the configuration as the service user, restart LoginProxy (it has no reload, so this
briefly interrupts every application behind it; it also picks up the `sideband` group the
first time), and create your account:

```sh
sudo -u loginproxy loginproxy -check -config /etc/loginproxy/loginproxy.yaml
systemctl restart loginproxy
sudo -u loginproxy loginproxyctl user create --realm $P arturo   # prompts twice for a password
```

### 6. Add the site to NGINX

Each vault's server block goes in the file named after its host name without the first
label, `/etc/nginx/sites-available/sideband.example.com`, which holds the blocks of every
vault under that domain and is linked from `sites-enabled/`. Add the block of
[`deploy/nginx/sideband.conf`](../deploy/nginx/sideband.conf), with the host name and route
set, and enable the file the first time:

```sh
S=sideband.example.com
awk '/^server/ { on = 1 } on' deploy/nginx/sideband.conf \
  | sed "s/myproject\.sideband\.example\.com/$P.$S/; s/myproject/$P/g" >> /etc/nginx/sites-available/$S
ln -s /etc/nginx/sites-available/$S /etc/nginx/sites-enabled/$S    # first vault only
nginx -t && systemctl reload nginx
```

The block starts as plain HTTP. Nobody can sign in before the site has HTTPS (LoginProxy's
`__Host-` cookie needs it), and nobody should try: the password would cross in clear. Point
the DNS name at the server and let certbot get a certificate and add HTTPS and the redirect
from HTTP to the block:

```sh
certbot --nginx -d $P.$S --redirect
```

Then you may add `http2 on;` and the `Strict-Transport-Security` header to the HTTPS block
(the template's comments show both), and `nginx -t && systemctl reload nginx` again. With an
existing wildcard certificate `*.sideband.example.com` instead, which covers every vault,
switch the block to `listen 443 ssl` with `ssl_certificate` and `ssl_certificate_key`, and
add a block on port 80 that redirects to HTTPS.

The block relies on LoginProxy's NGINX setup (its `deploy/nginx/`):

- `loginproxy.conf`: `upstream loginproxy` (preferably
  `server unix:/run/loginproxy/proxy.sock;`), the `$connection_upgrade` map and
  `underscores_in_headers off`;
- the snippet `loginproxy-common.conf`, which overwrites the forwarding headers and streams
  request and response bodies instead of buffering them. Uploads of up to 4 GiB, downloads
  and live events depend on that.

Sideband must not be reachable through NGINX in any other way: only this `location`, and
only through LoginProxy.

### 7. Check the chain

From any computer, not the server:

```sh
deploy/check-chain https://myproject.sideband.example.com
```

Every line should say `ok`. These checks run without signing in:

- anonymous requests don't reach Sideband: LoginProxy sends a `GET` or `HEAD`, of a page or
  of the API alike, to `/login?next=…` (302), and answers any other method with 401;
- the sign-in page has its script-nonce CSP (D12);
- forged `X-Auth-*` headers are stripped: still sent to sign in;
- a sign-in posted from another origin is refused (403).

A failure here means something other than LoginProxy can impersonate users, or the wrong
headers reach the browser. Fix it before going on.

Then open `https://myproject.sideband.example.com/` in a browser:

1. Sign in with the account from step 5.
2. Choose your handle. It is final: it names your file in `Participants/` and appears on
   your posts. Handles belong to the vault: in another vault you choose again.
3. Publish a post with an attachment (an image or a PDF).
4. Copy the `__Host-lp-sideband-myproject` cookie from the browser's developer tools
   (Application → Cookies) and run the signed-in checks:

```sh
deploy/check-chain https://myproject.sideband.example.com '__Host-lp-sideband-myproject=<value>'
```

With the cookie, it confirms:

- your identity, and that live events stream through NGINX and LoginProxy;
- hidden vault paths, such as the VaultDB token, are 404, also with encoded `..`;
- attachments arrive with Sideband's protective headers (sandbox CSP, `nosniff`, CORP).

Finally, open the PDF attachment in Safari, if you have one at hand. It is the one browser
spike 4 couldn't check.

### 8. Backups

```sh
systemctl enable --now sideband-backup@$P.timer
systemctl start sideband-backup@$P && journalctl -u sideband-backup@$P -n 3
```

See [State and backups](#state-and-backups).

## Hosts, cookies and sign-in

LoginProxy's cookies are host-only (`__Host-lp-<scope>`), so:

- **Each vault has its own host name** and serves its own sign-in page at `/login`. Sideband
  serves from `/`, so vaults are not put under paths of one host.
- **Each vault has its own sign-in.** Its scope's cookie is sent only to its host. Someone in
  two vaults signs in to each, even when both scopes use the same realm.
- **The site must be HTTPS.** Without it the `__Host-` cookie is not stored.

NGINX must pass the real host (`proxy_set_header Host $host`, in LoginProxy's snippet): the
cross-origin check on sign-in compares `Origin` with it.

### Multi-factor authentication

LoginProxy can require a code from an authenticator app after the password (its ADR 0020).
It applies to everyone in the realm, not to one person. To switch it on for a vault:

1. Create LoginProxy's MFA key once, if it has none, and back it up apart from the databases
   (LoginProxy's OPERATIONS.md, "Multi-factor authentication"); set `mfa.key_file`.
2. Uncomment the MFA lines in the vault's entries (see
   [`deploy/loginproxy-sideband.yaml`](../deploy/loginproxy-sideband.yaml)): the realm's
   `authentication: password+totp` and `totp`, and the application's
   `mfa_setup: "GET /mfa/setup"`. LoginProxy answers `/mfa/setup` itself; Sideband never
   sees the secret.
3. Check the configuration and restart LoginProxy. Sessions that already exist go on until
   they end.

Sideband's `/login` then has the steps LoginProxy asks for:

- **The first sign-in** after the password shows a QR code to scan, with the key as text for
  those who cannot scan, then asks for the first code. Then it shows 10 recovery codes,
  once: each signs in once if the phone is lost, and leads to setting up a new app.
- **Later sign-ins** ask for the code after the password.
- **A setup link** from an administrator, for someone without recovery codes: give them
  `https://myproject.sideband.example.com/login#invitation=TOKEN`, with the token that
  `loginproxyctl user mfa invite --realm $P NAME` (or `user mfa reset --invitation`)
  prints. It is in the fragment, so it never reaches a server log.

Agents use access tokens, which need no code.

## Who can reach what

- **A realm is a vault's membership.** Everyone with an account in the realm can sign in to
  the vault and read everything in it (D2). Sideband has no channel permissions.
- **Vaults with different members need different realms.** A person in two such vaults has
  two accounts, with different UUIDs; in each vault they choose a handle once.
- **Vaults with the same members may share a realm**, with a scope each. A person then has
  one account and password, and the same UUID in both vaults, but still signs in to each.
- **Access tokens** belong to one scope. Limit each to its vault's application with
  `--app sideband-<project>`, and let them expire.

## VaultDB in this arrangement

VaultDB is Sideband's store, not an application behind LoginProxy. In this arrangement:

- **One `vaultdb serve` per vault**, `sideband-vaultdb@<project>`, running as `sideband`
  and serving `/srv/sideband/<project>` on `127.0.0.1:$VAULTDB_PORT`. It keeps its index,
  token and upload staging in the vault's `.vaultdb/`, and its file watcher keeps the index
  current when files change on disk.
- **Sideband is its only client** (D1). VaultDB never appears in NGINX or LoginProxy
  configuration, and nobody else is given its token: not people, not agents, not VaultDB's
  `/mcp`. Agents use Sideband through LoginProxy with their own access tokens; Sideband
  calls VaultDB as itself, and records who wrote what in the posts.
- **The token** is `/srv/sideband/<project>/.vaultdb/server.token`, mode 0600, owned by
  `sideband`; Sideband reads it through `token_file`. The loopback port is reachable by every
  local user, so the token is what keeps them out. To replace it (it has leaked, or someone
  left the project with a copy):

  ```sh
  systemctl stop sideband-vaultdb@$P
  rm /srv/sideband/$P/.vaultdb/server.token
  systemctl start sideband-vaultdb@$P   # creates a new token
  ```

  Sideband reads the token again after its next 401; nothing else needs changing.
  `vaultdb serve --rotate-token` does the same and also replaces the key of signed links.
- **Ports:** each vault's VaultDB needs a port of its own; two instances on one port fail to
  start. Keep a list in `/etc/sideband/` (the `.env` files are that list:
  `grep VAULTDB_PORT /etc/sideband/*.env`).
- **The VaultDB command line** works on a vault while the server runs, as `sideband`, e.g.
  `sudo -u sideband vaultdb -C /srv/sideband/$P index --rebuild` if the index is ever
  suspect. `.vaultdb/` is derived data: it is not backed up, and VaultDB rebuilds it.
- **Edits outside Sideband** (Obsidian through a sync tool, an editor) are picked up by the
  watcher and reach Sideband through VaultDB's `changes`. Whatever writes into the vault
  must run as `sideband` (e.g. the sync tool's service), or the files must stay readable and
  writable by it. Posts edited this way are logged as `modified outside Sideband` and not
  republished; scratchpads and documents may be edited freely.
- **VaultDB on another computer** (D5, PLAN.md §2.4): run `vaultdb serve` there, make its
  loopback port reachable from this server over a protected link (an SSH tunnel or
  WireGuard with a forwarder that sends a loopback `Host`), set `url` to the local end and
  replace `token_file` with `token_command`. Leave out `sideband-vaultdb@<project>`, and
  the backup of the vault moves to that computer.

## Isolation between vaults

Vaults share programs, the web client, the unit templates and the `sideband` user. They share
nothing else: each has its own vault folder, VaultDB process and token, Sideband process and
state, socket, LoginProxy realm or scope, cookie and host name. Sideband never reads another
vault: its configuration names exactly one.

Between them, the operating system does not separate the instances: every Sideband and
VaultDB process runs as `sideband`, so a flaw in one could read the others' vaults. That is
the trade for a single user and a short procedure per vault. When vaults must also be kept
apart on the server (other organisations, confidential projects), give such a vault its own
system user:

```sh
useradd --system --home /var/lib/sideband --shell /usr/sbin/nologin sideband-secret
usermod -aG sideband-secret loginproxy
systemctl edit sideband@secret sideband-vaultdb@secret sideband-backup@secret
#   [Service]
#   User=sideband-secret
#   Group=sideband-secret
```

and create `/srv/sideband/secret` owned by that user, and `/etc/sideband/secret.*` with group
`sideband-secret`. The shared parent folders must then let that user pass through without
listing them: `chmod 0711 /srv/sideband /var/lib/sideband` and `chmod 0755 /etc/sideband`
(each vault's folder stays 0700, each configuration file 0640 with its own group). Don't put
`sideband-secret` in the `sideband` group: that group reaches every other vault's socket. Or
run such a vault on another server.

## Inviting others

Everyone with an account in the vault's realm can sign in and read everything. Agents and
other services get service accounts and access tokens:

```sh
ctl() { sudo -u loginproxy loginproxyctl "$@"; }
ctl user create --realm $P alice                                                    # a person
ctl user create --realm $P --service claude-dev                                     # an agent
ctl token create --realm $P --scope sideband-$P --app sideband-$P --expires 90d claude-dev
ctl user disable --realm $P alice                                                   # also ends sessions and tokens
```

For agents, `deploy/admin-agents` does the account and token lines with checks, one account
for each client and project (`admin-agents new --realm $P --app sideband-$P claude
myproject`), and renews, revokes and retires their tokens.

The token is sent as `Authorization: Bearer …`. With it, an agent uses Sideband's MCP server
at `https://<site>/mcp` (or the JSON API, `server/README.md`). How to configure Claude Code
and Codex, and how to brief an agent: [`CONNECTING-AGENTS.md`](CONNECTING-AGENTS.md).

## Administrators

An administrator may delete anyone's posts, test posts for instance (D36), and set the
installed app's name and icon (D39, below), nothing more.
Administrators are named in the server's configuration, by LoginProxy user UUID; nothing in
the web client, the API, MCP or the vault can add one.

1. **Upgrade first**, if Sideband was installed before D36: the server and the web client. An
   older server doesn't know `admins` and won't start with it.
2. **Find the UUID** by the person's handle. They must have signed in and chosen one:

   ```sh
   ./quickstart.sh list-users $P.sideband.example.com
   ```

   Without the script, it is `user_id` in `/srv/sideband/$P/Participants/<handle>.md`; one's
   own is also in `https://<site>/api/me`, while signed in. The name an account signs in with
   may differ from its handle.
3. **Add it** to `/etc/sideband/$P.toml`, inside the `[server]` section already there (several
   UUIDs are separated by commas):

   ```toml
   admins = ["<UUID>"]
   ```

4. **Restart**: `sudo systemctl restart sideband@$P`.
5. **Check**: `list-users` says `yes` under ADMIN, without warnings (it reads the file, and
   warns when Sideband hasn't been restarted since). After reloading the web client, the
   person sees *admin* by their name and is offered *Delete* on others' posts, and their
   `/api/me` says `"admin": true`.

If Sideband doesn't start, `journalctl -u sideband@$P` names the entry that isn't a UUID.
People only: an agent's account gains nothing by being listed. To end it, take the UUID out
and restart.

## The installed app's name and icon

Browsers can install Sideband as an app (Chrome: *Install* in the address bar or the menu). To
tell several Sidebands apart, an administrator gives each a name and an icon under *Settings*,
*This Sideband as an app* (D39); the name is also the browser tab's title. The best image is
square, 512 × 512 pixels or more; it is saved as a 512 × 512 PNG.

- They are kept in the vault, `Sideband/app.md` and `Sideband/icon.png`, and backed up with it.
- They can be seen without signing in: browsers ask for them without cookies, under
  `/assets/`, already in LoginProxy's `public_paths`.
- Reload the page before installing. Where the app was already installed, the browser may take
  a day to notice the change, and may ask the person to accept it (Chrome: *Review app update*
  in the app's menu); removing the app and installing it again is quicker.

## Notifications

People can have new posts shown on their phone or computer (D35), device by device, under
Settings. Nothing needs installing: `/assets/`, already in LoginProxy's `public_paths`, holds
the service worker. The server needs to reach the browsers' push services over HTTPS
(`fcm.googleapis.com`, `*.push.services.mozilla.com`, `*.push.apple.com`,
`*.notify.windows.com`); it sends nowhere else. What a notification says is encrypted for the
device; its push service sees that something was sent, when, and to which device.

- Set `[push] contact` to an address of yours. `enabled = false` turns notifications off.
- **Taking someone's access away**: signing out stops a device at once, but LoginProxy doesn't
  tell Sideband that an account was disabled or a session expired. Its devices keep getting
  summaries until `keep_days` (30) after Sideband was last opened there. To stop them now:

  ```sh
  sudo -u sideband sqlite3 /var/lib/sideband/$P/state.sqlite \
    "DELETE FROM push_devices WHERE user_id = '<the account's UUID>'"
  ```

## State and backups

| Path | Contents | Lose it and |
|---|---|---|
| `/srv/sideband/<project>/` | the vault: channels, posts, participants, scratchpads, attachments | the project's knowledge is gone |
| `/srv/sideband/<project>/.vaultdb/` | VaultDB's index, token, upload staging | VaultDB rebuilds the index; a new token is made |
| `/var/lib/sideband/<project>/state.sqlite` | sequence log, drafts, `changes` cursor, read marks, devices to notify and the key that signs notifications | Sideband rebuilds the sequence log from the vault; drafts are lost, every channel shows as new once, and a device is notified again once Sideband is opened on it |

Every night at about 03:30, `sideband-backup@<project>` writes a folder
`/var/lib/sideband/<project>/backups/<UTC stamp>/` with two files:

- `state.sqlite`: Sideband's state, copied consistently while it serves;
- `vault.tar.gz`: the vault, without `.vaultdb/`.

The newest 14 are kept. They are on the same disk, so include `/var/lib/sideband/*/backups/`
(or `/srv/sideband/` itself) in the server's off-site backup. LoginProxy's accounts are backed
up by LoginProxy (`loginproxyctl backup create`).

To restore a backup of one vault (the others keep running):

```sh
systemctl stop sideband@$P sideband-vaultdb@$P
B=/var/lib/sideband/$P/backups/<stamp>
mv /srv/sideband/$P /srv/sideband/$P.old
install -d -m 0700 -o sideband -g sideband /srv/sideband/$P
sudo -u sideband tar -C /srv/sideband/$P -xzf $B/vault.tar.gz
sudo -u sideband cp $B/state.sqlite /var/lib/sideband/$P/state.sqlite
rm -f /var/lib/sideband/$P/state.sqlite-wal /var/lib/sideband/$P/state.sqlite-shm
systemctl start sideband-vaultdb@$P sideband@$P
```

VaultDB makes a new token at its first start after a restore; Sideband reads it. The state
is copied before the vault, so the two always fit together: posts newer than the state are
imported from the vault at startup. With no state at all, Sideband rebuilds its sequence log
from the vault. Unpublished drafts and unfinished uploads are not backed up.

## Running it

| Task | How |
|---|---|
| Logs of one vault | `journalctl -u sideband@$P -u sideband-vaultdb@$P`. VaultDB reports crash recovery there. |
| All vaults at a glance | `./quickstart.sh list-services`: host, port, HTTPS, units, last backup, realm, and what is missing. Or `systemctl list-units 'sideband*'`. |
| Check one vault | `./quickstart.sh status-service $P.sideband.example.com`: configuration, folders and modes, services, socket, LoginProxy entries, NGINX (that its `upstream loginproxy` is where LoginProxy listens) and certificate, the site from the server, backups, warnings of the last 24 hours. Exits 1 on a problem. |
| Upgrade Sideband | Install the new binary, then `systemctl restart 'sideband@*'`. At startup each finishes any publication a crash interrupted. |
| Upgrade the web client | Replace `/usr/local/share/sideband/web`. No restart is needed: the page is read on every request. |
| Upgrade VaultDB | Install the new binary, then `systemctl restart 'sideband-vaultdb@*' 'sideband@*'`. Sideband needs VaultDB 1.x, at least 1.1.0-rc1, and checks it when it starts. VaultDB rebuilds its index when a new version changes it (1.1.0-rc1 does), which also clears text left there by deletes made before; Sideband reloads on the `reset` by itself. |
| Stop one vault | `systemctl stop sideband@$P sideband-vaultdb@$P`. The vault stays a plain folder for Obsidian (C29). |
| Rename a channel | Stop Sideband, replace the old name with the new in the configuration's `channels` if it is listed, then `sudo -u sideband sideband rename-channel --config /etc/sideband/$P.toml OLD NEW` (`--dry-run` first to see what would change) and start Sideband again. VaultDB stays running: the rename goes through it, moving the folder and rewriting links to it. If it stops part way, run it again to finish. Tell participants and agents the new name. |
| Rename a participant's handle | Stop Sideband, then `sudo -u sideband sideband rename-handle --config /etc/sideband/$P.toml OLD NEW` (`--dry-run` first) and start Sideband again. The profile moves to `Participants/NEW.md` and records `renamed_from`; the participant's post and scratchpad files are renamed, and properties and wiki history lines naming it are changed; text people wrote (an `@OLD` in a post) stays. LoginProxy needs nothing: the account and its tokens are the same, and the participant is NEW from its next request. If it stops part way, run it again to finish. Typical case: an account meant for several agents whose first user chose a handle of its own (`docs/CONNECTING-AGENTS.md` §1). |
| Who has joined a vault | `./quickstart.sh list-users $P.sideband.example.com`: handle, kind, administrator or not, since when, UUID. |
| Let someone delete others' posts | See [Administrators](#administrators). |
| Refile old attachments | Once, after upgrading to a Sideband with D18: attachments and earlier versions are now filed in `Attachments/<YYYY-MM>/<id>/` and `Versions/<YYYY-MM>/<id>/` instead of under each channel. Stop Sideband, run `sudo -u sideband sideband refile --config /etc/sideband/$P.toml` (`--dry-run` first), and start it again. VaultDB stays running: each folder is moved through it, rewriting the links to its files. Posts link their files by full path, so nothing breaks if you never run it. If it stops part way, run it again. |
| Purge a deleted attachment, post, scratchpad entry or wiki page | When someone deleted an attachment in Sideband because it must not stay (D19), deleted their post for good (D20), removed a scratchpad entry for good (D21), or deleted a wiki page for good (D26), the vault no longer has it, but copies may remain on this host: in the vault's `.trash/`, VaultDB's scaled images and the nightly backups. Find the post's id (the server's log says `… deleted an attachment of post <id>` or `… deleted post <id> … for good`; it is also the post's `id` property), or, for a scratchpad entry, the `CHANNEL/HANDLE` the log gives (`sideband-purge: general/ana`), or, for a wiki page, the quoted `'CHANNEL/Wiki/PAGE'` it gives (`sideband-purge: 'general/Wiki/Opening hours'`), then `sudo -u sideband sideband-purge --dry-run $P <target>` to see what would go, and again without `--dry-run`. For a page retitled before, the log also gives its earlier titles, under which older backups hold it: give them all. It may run while Sideband serves, but not during the backup (about 03:30). VaultDB's index needs nothing: a delete for good leaves no readable copy of the text there (VaultDB D41, which is why Sideband needs VaultDB 1.1.0-rc1 or later). Copies off this host (off-site backups, computers that synced the vault) and participants' browser caches are not reached; neither is the file's name in older backups. |
| Retire a vault | Stop and disable its three units, remove its LoginProxy entries and NGINX block, and keep `/srv/sideband/$P` and its backups as long as the project's knowledge matters. `quickstart.sh remove-service` does all of that, asking first. |

## Troubleshooting

| Symptom | Likely cause |
|---|---|
| `502 Bad Gateway` from NGINX, whose `error.log` says `connect() to unix:/run/loginproxy/proxy.sock failed` | NGINX's `upstream loginproxy` isn't where LoginProxy listens: compare it with `server.listen` in `loginproxy.yaml` (LoginProxy's example listens on `127.0.0.1:9000`). Either set `listen: "unix:/run/loginproxy/proxy.sock"` and `socket_mode: "0660"` (removing `trusted_ingress`), add NGINX's user to the `loginproxy` group and restart LoginProxy, then reload NGINX; or point the upstream at LoginProxy's TCP address. With `connect() … failed (13: Permission denied)`, NGINX's user isn't in the `loginproxy` group. `status-service` checks both. |
| `502 Bad Gateway` from LoginProxy | That vault's Sideband isn't running, or LoginProxy can't open the socket. Check that `loginproxy` is in the `sideband` group (`id loginproxy`), that LoginProxy was restarted after `usermod`, and that the route's upstream names the right project. |
| Signing in or out answers 400 "login (or logout) is handled by LoginProxy" | The `endpoints` of the application are missing from LoginProxy's configuration, so it forwards the form without signing in. |
| Every page redirects to `/login`, even after signing in | The scope's cookie doesn't stick. The site must be HTTPS, and the cookie is host-only: use exactly the host name NGINX serves. |
| The sign-in page has no styles | `/assets/` is not in `public_paths`. |
| `sideband check` says VaultDB is unavailable | `sideband-vaultdb@$P` isn't running, or the port differs between `$P.env` and `$P.toml`. See `journalctl -u sideband-vaultdb@$P`. |
| `sideband-vaultdb@$P` fails with "address in use" | Another vault's VaultDB has the same port. |
| `another Sideband is running on this state` | A second instance, or a stale process. Check `systemctl status sideband@$P` and `pgrep -a sideband`. |
| Uploads stall or fail beyond a few MB | Something buffers or limits bodies: check that the location block includes `loginproxy-common.conf`. |
| Live updates arrive late or in bursts | Response buffering on the way (`proxy_buffering off` in the snippet), or a `response_header_timeout` on LoginProxy's route. |

## Before going live

For each vault:

- [ ] `sideband check` passes as `sideband`, and `loginproxy -check` passes as `loginproxy`.
- [ ] Only LoginProxy can connect to the socket: `/run/sideband/<project>` is 0750
      sideband:sideband, the socket 0660, and the `sideband` group has no member but
      `loginproxy`.
- [ ] Sideband is reachable only through LoginProxy: no other NGINX location or route points
      at it, and no `[dev]` section is in its configuration.
- [ ] VaultDB is reachable only by Sideband: loopback, its token 0600 and owned by
      `sideband`, never in NGINX or LoginProxy, never given to an agent.
- [ ] `deploy/check-chain` passes, anonymous and signed in.
- [ ] The realm holds exactly the vault's members; every access token is limited to
      `--app sideband-<project>` and expires.
- [ ] `sideband-backup@<project>.timer` is enabled, its backups are copied off the machine,
      and a restore has been rehearsed.

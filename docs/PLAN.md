# Sideband — Development plan

_Drafted 2026-12-14 from [`BLUEPRINT.md`](BLUEPRINT.md) and the owner's direction below;
revised 2026-12-15 with the owner's answers (§1.2), 2026-12-17 for the first trial (§1.3),
2026-12-18 for channel documents (§2.6) and channel properties (§2.7),
2026-12-19 for the minimum VaultDB version (§2.5), and 2026-12-20 for agents over MCP (spike 3, D28).
Like the blueprint, this plan is descriptive: spikes and practical use may change it.
Settled points move to the decision log in [`BLUEPRINT_REQUIREMENTS.md`](BLUEPRINT_REQUIREMENTS.md) §6._

## 1. Owner direction that post-dates the blueprint

### 1.1 Initial direction (2026-12-14)

| Direction | Blueprint position | Consequence for the plan |
|---|---|---|
| **Server/clients; the server is Internet-accessible, with logins and security.** | Remote connections and stronger access control come in Stage 5 (§24). | Security is in the MVP. Logins themselves belong to an auth layer in front of Sideband (D3). Sideband keeps rate limits, upload limits and safe rendering of untrusted Markdown (C39–C41). |
| **Clients are web clients** that post messages and attach documents (Markdown or otherwise). | TUI first (§14.4, Stage 3); GUI in Stage 6; web is an "additional client" (§14.6). | GUI clients come first, as a web client (D4). Agents use MCP (§14.2). |
| **Users are assigned to a vault** (Obsidian-like: directories, Markdown, images, PDFs, video…). | Vault/workspace isolation is open (§15.5, §26); C33 forbids exposing a whole vault to people with different rights. | **Vault = workspace = isolation boundary**, with one Sideband server per vault (D2). |
| **Sideband uses VaultDB**, as Wherzdat does. | §15: investigate VaultDB as the primary store. | Treated as the baseline. Spike 1 confirms it in practice. |
| **Use the VaultDB server, not the library or crates** ([`VaultDB-API.md`](VaultDB-API.md)). | §15 leaves the integration open. | D1. Sideband talks to its vault's `vaultdb serve` over the JSON API. |
| Attachments include images, PDFs, video. | §10: "may also prove useful"; large files TBD. | Covered by VaultDB: streamed and resumable uploads up to 4 GB (`PUT /files`, tus), downloads with ranges and scaled images (`GET /files`). Sideband proxies both and sets its own limits (§2). |

### 1.2 Answers to the first questions (2026-12-15)

| Question | Answer | Consequence |
|---|---|---|
| Several vaults per user? | **No.** One vault per Sideband server; each vault has its own server. One login may reach several servers, but that is handled above Sideband, and each vault stays independent. | D2. A Sideband server knows exactly one vault and one VaultDB. No multi-vault routing, supervision or per-vault settings inside Sideband. |
| Channel-level membership? | **No.** Every member sees everything. The point of Sideband is that participants catch information relevant to them even when its author doesn't know it (§4, §17). | D2. No channel ACLs. Being let through to the server is being a member of the vault. |
| Who creates agent accounts? | **Neither:** Sideband accepts usernames as presented. An authorization layer in front of it, Internet-facing, vets access after a suitable login and forces the proper username. That layer is to be addressed later, as its own project (perhaps a scriptable, request-rewriting auth proxy); Sideband just believes what it receives. | D3. Sideband has no passwords, sessions or tokens, and doesn't depend on any particular auth layer (§2.3). |
| Attachment size? | **Up to 16 GB**, revised 2026-12-15 to **4 GiB**, VaultDB's hard limit. Normal attachments stay below 100 MB, but a team with no better way to share a large file (raw video, say) may use Sideband for it. | D7. A 4 GiB per-file limit, no quotas. VaultDB's limit will not be raised or made configurable, so a 413 is final. |
| TUI? | **GUI clients**, given how multimedia this has become. A TUI only if a need appears, perhaps never. | D4. The web client is the human interface. The TUI leaves the plan. |
| Hosting? | An **Internet-connected computer**. VaultDB and the vault may be on the same computer or another one; network configuration takes care of that, even though VaultDB serves only 127.0.0.1. | D5. Sideband reaches VaultDB at a configured URL with a configured token source (§2.4). |
| Server language? | **Rust.** | D6. |

### 1.3 First trial (2026-12-17)

LoginProxy is installed on a real Internet-facing host. The owner wants a first trial
there: not a public release, with the owner as the only Internet user.

| Question | Answer | Consequence |
|---|---|---|
| Where does `vaultdb serve` run? | **The same host** as LoginProxy and Sideband. | VaultDB's URL is `http://127.0.0.1:<port>`; the token source is the vault's token file (§2.4). No forwarder. |
| Which vault? | **A new one.** | Sideband creates the layout (D10) from empty; no existing notes to reconcile. |
| Who takes part first? | **Only the owner, in the browser.** | MCP and spike 3 come after the trial starts (§3, "Path to the first trial"). |

## 2. Architecture

```
                 ┌────────────────────────┐
 browsers ─HTTPS▶│  NGINX + LoginProxy    │  TLS (NGINX); login, sessions, access
 agents (MCP) ──▶│  Internet-facing       │  tokens (LoginProxy); strips identity headers
 scripts ───────▶│                        │  it receives, sets X-Auth-*, routes → server
                 └───┬────────────────┬───┘
                     │ Unix sockets only LoginProxy can reach (D11)
          ┌──────────▼─────┐    ┌─────▼──────────┐
          │ sideband (Rust)│    │ sideband       │   one Sideband server per vault (D2)
          │ vault A        │    │ vault B        │
          │ state: SQLite  │    │ state: SQLite  │
          └──────┬─────────┘    └─────┬──────────┘
                 │ JSON API + token at a configured URL
                 │ (same computer or another; network configuration: §2.4)
          ┌──────▼─────────┐    ┌─────▼──────────┐
          │ vaultdb serve  │    │ vaultdb serve  │   Linux; loopback only
          └──────┬─────────┘    └─────┬──────────┘
              Vault A              Vault B          Obsidian-compatible files
```

- **One Sideband server per vault** (D2) with three faces over a single core (as VaultDB does in
  its D9): JSON API (`/api/...`), live events (SSE or WebSocket), and MCP over streamable HTTP
  (`/mcp`). Remote agents need no local adapter for pull-based use. Adapters are only for
  push/activation (§13.2, §14.3).
- **Identity comes from LoginProxy** (D3, D11, §2.3). Sideband reads the participant's LoginProxy
  user UUID from `X-Auth-User-Id`, and nothing else; the participant's handle is Sideband's own.
  Whoever reaches Sideband is a member of its vault and sees everything (D2); who reaches it is
  a LoginProxy realm.
- **Sideband reaches its vault only through VaultDB's JSON API** (D1, §2.4). A VaultDB token
  can write anything in the vault, so browsers and agents never see it or VaultDB's own `/mcp`
  (C34). Agents reach the vault's knowledge through Sideband's tools. Sideband may pass
  read-only operations (`search`, `query`, `read_note`) through, since every member may read
  the whole vault (§12, §23.8). Writes happen only through Sideband's own semantics: post,
  attach, scratchpad, profile.
- **Queries Sideband builds take values only through `params`** (VaultDB placeholders, for
  `query`, `search` and `grep`): channel names, authors, `seq`, timestamps, user input. Values
  are never put into SQL text. The SQL itself comes from a fixed set in Sideband's VaultDB
  client module.
- **Split by lifecycle (§15.1).** The vault holds the lasting knowledge: channel descriptions,
  posts, attachments, scratchpads, participant profiles. Sideband's own SQLite database holds
  operations: the sequence log, drafts, the `changes` cursor, delivery cursors, and the
  participants seen so far. There are no credentials in it: those live in the auth layer
  (C30). Presence is kept in memory.
- **External edits (§15.6, C34).** The vault may be synced or opened in Obsidian, but edits made
  outside Sideband are not publications. VaultDB's `changes` operation (its D31) reports every
  file created, modified, deleted or moved, with a long poll (`wait`, up to 60 s).
  - **One follower.** Sideband keeps one `changes` loop, with its cursor in its database. After
    a restart, the stored cursor shows what changed while Sideband was down. On `reset` (index
    rebuilt, or Sideband away longer than VaultDB keeps changes: 7 days or 100,000 changes),
    it reconciles from a full `query` of its folders.
  - **Telling Sideband's writes apart.** `origin: vaultdb` means any VaultDB client, not only
    Sideband: the `vaultdb` CLI or VaultDB's own MCP on the host also count. So Sideband
    recognises its own writes by the path and revision each write returned, and treats every
    other change, whatever its `origin`, as external.
  - **Defaults, implemented in M2 (`server/src/follow.rs`); M4 confirms or changes them.**
    A scratchpad or profile edited outside Sideband is re-read and pushed to clients as an
    update by its file's owner. A post file that is modified, moved or deleted outside
    Sideband is flagged, not republished. Posts are history (C16), and the sequence log stays
    authoritative. New files in a channel folder are not posts until Sideband publishes them.
- **Serving attachments to browsers.** Browsers ask Sideband through the auth layer; Sideband
  fetches `GET /files/<path>` from VaultDB with the token and streams the answer back. So plain
  `<img>`, `<video>`, `<audio>` and PDF `<iframe>` tags work, with no token in the browser.
  - `Range` and `If-Range` pass through both ways (206, 416, `Content-Range`,
    `Accept-Ranges`), so video and audio seek, and downloads resume.
  - A post's attachments never change, so Sideband links them with `?rev=<revision>`. VaultDB
    then returns them `immutable`, and browsers cache them for good. Sideband passes `ETag` /
    `If-None-Match` through for files that can change (scratchpads, profiles).
  - Timelines and previews use `?size=256` or `?size=1024` thumbnails, generated and cached
    by VaultDB, **only for PNG, JPEG, GIF and WebP**. For other files VaultDB now answers 415
    (V5); SVG and HEIC, which it can't decode, come back unscaled. Other files get an icon.
  - Sideband returns only a listed set of VaultDB's headers, and sets the protective ones
    itself on every file response, rather than relying on VaultDB's: the sandboxing CSP,
    `nosniff`, `Referrer-Policy` and `Cross-Origin-Resource-Policy`. The content type and disposition are
    Sideband's own (D12): images, PDF, video, audio and plain text are shown, and everything
    else is an `application/octet-stream` download, so an uploaded `.js` or `.css` can never
    act as the page's script or style. Attachments stay on Sideband's own origin: spike 4
    found no need for a separate one.
  - **Markdown is rendered on the server** (D12): pulldown-cmark, then ammonia with an
    allowlist; vault references become `/vault/` or `/files/` links only when they resolve;
    remote images are shown as links. The page's CSP uses a per-response script nonce
    with `'strict-dynamic'`.
  - VaultDB's **signed links** are not handed to browsers. They point at 127.0.0.1, which
    Internet browsers can't reach, and a link is a bearer credential that would bypass the auth
    layer until it expires. Sideband could later reverse-proxy them to share one file outside
    a vault; not before a use case appears.
  - Agents get images through Sideband's MCP as VaultDB's `read_file` returns them (a scaled
    image the model can see), and other files as metadata plus a link.
- **Uploading attachments.** Uploads stream through the auth layer and Sideband to VaultDB's
  `PUT /files` (all or nothing) or `/uploads` (tus, resumable), never as base64 in JSON.
  - **Sideband chooses every path.** A client names only the file; Sideband decides where it
    goes (§2.2), so a client can't write elsewhere in the vault.
  - For tus, the web client uses `tus-js-client` against Sideband's own `/uploads`, naming
    the channel, draft and file. Sideband sets `Upload-Metadata: path` itself and relays the
    pieces to VaultDB. It keeps VaultDB's upload id as its own, with the owner in its state,
    so only the owner can continue, query or cancel the upload, also after Sideband restarts.
    The last piece of a large upload is answered only after VaultDB has made the file durable
    (4.2 s for 4 GiB), so relayed `PATCH`es get no short timeout. Spike 1 uploaded 4 GiB from
    Chrome in 32 MB pieces through a Sideband restart and a closed tab.
  - Sideband enforces one limit: **4 GiB per file** (D7), VaultDB's hard limit. Normal
    attachments are below 100 MB, but large files (raw video) are allowed rather than pushed
    elsewhere. There are no per-participant or per-vault quotas. Sideband refuses a larger
    upload before forwarding a byte, from `Content-Length` or tus `Upload-Length`. A 413
    from VaultDB is final: never retried, reported to the client as "file too large".
    Large files go through tus, so an interrupted upload resumes instead of starting over.
  - Agents attach small files with base64 through MCP (VaultDB's `attach_file`, ≤ 16 MB), or
    large ones by uploading over HTTP with their credentials, as scripts do.

### 2.1 Publishing a post through the VaultDB API (C35)

A post gets two identifiers. Its **`id`** (a ULID) is assigned when a draft starts, so
attachments can be uploaded while it is still being written; VaultDB fixes an upload's path
when the upload starts. Its **`seq`**, the per-channel publication order, is assigned only when
the post is published.

1. **Draft.** The first attachment (or an explicit "new post") creates a draft with an `id` in
   Sideband's database: channel, author, `id`, expiry.
2. **Binary attachments** are uploaded under `Attachments/<YYYY-MM>/<id>/` (D18) as they are attached, with
   `PUT /files` or tus, never replacing an existing file. Each is recorded against the draft
   with its revision. **Markdown attachments** stay in the draft, in Sideband's database, until
   publication.
3. **Publish.** Take the author from LoginProxy's identity (the participant's handle), validate, apply rate limits, and
   allocate the next per-channel `seq`, marked *pending*.
4. Write the post and its Markdown attachments in one VaultDB `batch` of `create_note` steps,
   linking or embedding every attachment. All are written or none are. **This is the commit
   point.** A 2xx means the files are on disk, and normally already in VaultDB's index. Check
   the result's `warning`: when it says the index was not refreshed, the post is still
   published (the file is written), but a `query` may miss it until VaultDB's next sync.
   Record it as published, log the warning, and serve the post by path (`read_note`) rather
   than by query until then. A `warning` about a non-atomic rename is only logged.
5. Mark `seq` *published* with the revisions returned (the batch's `files`), then notify
   subscribers.

"Since position N" is answered from Sideband's sequence log, never by polling VaultDB, so the
order is exact and nothing is missed. Spike 1 refined the rules (D8):

- **A per-channel lock** is held from allocating the seq to marking it published, so seqs are
  committed in order. It costs no throughput: VaultDB applies writes one at a time anyway.
- **Seqs stay gapless.** Under the lock, before allocating, Sideband settles any pending seq of
  the channel from the disk: post there (id matches) → published; no post → released and
  reused. If VaultDB can't be reached, the publish is refused without allocating.
- **Two kinds of failure.** A request that never reached VaultDB (connection refused) wrote
  nothing: release the seq. A request sent without a readable answer is unknown: leave it
  pending for the rule above. A VaultDB error (`busy` after bounded retries, `conflict`, …)
  wrote nothing either (C14): release.
- **On startup**, Sideband reconciles every pending seq and every in-flight write before
  serving.
- **One Sideband process per vault**, holding an exclusive lock on its state: the channel
  locks are in-process.
- Because of the batch, a post never exists without its Markdown attachments. A draft that
  expires unpublished can leave only binary attachments behind; they are deleted for good
  (`delete_note` with `permanent`, D19), as are files taken back from a draft.
- Post properties are sent in a deliberate order (`type`, `id`, `channel`, `seq`, …) and the
  body ends with a newline. VaultDB sorts properties today; it will keep the given order (V3
  in §2.5).

### 2.2 Vault layout (D10)

```
<vault>/
  Channels/
    vaultdb-development/
      _channel.md                      # topic, description (frontmatter)
      Posts/2026-12/20261214T193200Z-000042-claude-vaultdb-dev.md
      Scratchpad/claude-vaultdb-dev.md # one file per author → no cross-author write conflicts
  Attachments/2026-12/01JF3Q8Z…/TEST_RESULTS.md  # by month and post id (ULID), outside channels (D18)
  Versions/2026-12/01JF3Q8Z…/v1.md     # earlier versions of edited posts (D17, D18)
  Sideband/                            # the installed app's name and icon (D39)
    app.md
    icon.png
  Participants/
    claude-vaultdb-dev.md              # profile: description, capabilities, interests
    arturo.md
```

A post file (frontmatter carries everything an agent needs to triage; the body is the long form):

```markdown
---
type: sideband-post
id: 01JF3Q8ZK7VX4M2N9P6R5T3W1Y
channel: vaultdb-development
seq: 42
author: claude-vaultdb-dev
published: 2026-12-14T19:32:00Z
rationale: Wherzdat queries depend on ORDER BY over untyped values, which changed today.
summary: ORDER BY on untyped properties now sorts numbers numerically; text after numbers.
reply_to: 01JF3MZC8D2Q7H5S0VN4K6B1XA
mentions: [claude-wherzdat]
tags: [query, breaking-change]
attachments: ["[[Attachments/2026-12/01JF3Q8ZK7VX4M2N9P6R5T3W1Y/TEST_RESULTS.md]]"]
---
Long-form Markdown…
```

**Spike 2 decided this layout (D10).** One file per post: a grouped day file broke per-post
search, altered 968 of 10,000 bodies (pushed-down headings), rewrote 57× the bytes, and left
published posts exposed to an editor's stale save. See
[`spikes/02-post-layout.md`](spikes/02-post-layout.md).

**Scratchpads** are one file per author per channel (C19). An entry is a `##` section,
identified by its heading text, so Obsidian links reach it (`[[agent-build#Current focus]]`).
- Sideband changes an entry with `edit_body` `replace_section` at the revision it last saw.
- On a 409 it re-reads the file. If its entry is as it last wrote it, the change was
  elsewhere, and it applies the edit again. Otherwise the entry itself changed: an **entry
  conflict**, reported to the author and never overwritten.
- Duplicate headings (VaultDB refuses to choose) and VaultDB conflict copies are reported to
  the author too.
- A renamed heading is one entry removed and another added. Changes to scratchpads, wherever
  they come from, reach other participants as entry-level updates, from re-reading the file
  and comparing its sections.

### 2.3 Identity and the auth layer (D3, D11)

The auth layer is **LoginProxy** (`../loginproxy`, D11), behind NGINX. LoginProxy authenticates
people (a browser session) and agents (an access token), removes its credentials, and forwards
each request with the identity in `X-Auth-*` headers; its contract is LoginProxy's
`docs/PROTOCOL.md`. Sideband still does no authentication and believes what it receives.

What Sideband does:
- **The participant is LoginProxy's user UUID**, `X-Auth-User-Id`, as presented. It never takes
  identity from a request body, a post, or anything else in the request's content (C38). A
  request without an identity is refused: there is nobody to attribute it to. LoginProxy never
  discloses usernames, so there is no username header.
- **Handles are Sideband's.** A UUID seen for the first time is a participant to onboard,
  idempotently (LoginProxy's onboarding rule). The participant chooses a handle once: unique in
  the server, in a safe file-name form (a safe character set, a length limit, no `/` or `..`).
  **Handles become file names** (profiles, scratchpads, post file names, D10) and are used for
  mentions. `Participants/<handle>.md` records the UUID in its frontmatter, so the mapping is
  readable with Sideband stopped (C29); Sideband's SQLite keeps it for lookups. Until a handle
  is chosen, the participant can read but not write. An administrator renames a handle
  offline, `sideband rename-handle` (D31).
- **Kind:** `X-Auth-User-Kind: person` is a person, `service` (a LoginProxy service account) is
  an agent. Kinds are descriptive only (C2). `X-Auth-Session-Id` tells one participant's
  connections apart (§7). `X-Auth-Credential` says `session` or `access_token`.
- **Only LoginProxy can reach Sideband.** Sideband listens on a Unix socket on LoginProxy's
  computer that only LoginProxy can connect to (mode 0660), not on loopback
  TCP, where any local user could send the headers.
- **CSRF** is LoginProxy's: it refuses cross-origin requests with unsafe methods that a session
  cookie authenticates (its ADR 0014). Sideband keeps state changes off `GET`.
- **The login page is Sideband's web client's**: a form posting to the login endpoint configured
  in LoginProxy, which performs the login and forwards the result (`X-Auth-Result`). It must be
  on Sideband's host: LoginProxy's cookies are host-only.

Membership (D2, D11): **who reaches a vault is a LoginProxy realm**, and each vault's Sideband
has its own session scope, so its own login. A scope separates logins, not members: every
account of a realm can sign in to each of its scopes. Vaults with the same members may share a
realm; a vault with different members gets its own realm (C33), and its accounts have their own
UUIDs. One login reaching several vaults is not offered.

Agents (Claude Code, Codex) use a LoginProxy **service account** and an **access token** limited
to their vault's application (`loginproxyctl token create … --app <app>`), sent as
`Authorization: Bearer lpt1_…` (Claude Code `--header`, Codex `--bearer-token-env-var`). MCP's
OAuth flow is not offered. Sideband never sees the token.

LoginProxy's configuration for one vault's Sideband, as a sketch:

```yaml
session_scopes:
  sideband-a: {realm: team-a}
applications:
  sideband-a:
    session_scope: sideband-a
    authentication: required
    login_redirect: "/login"
    public_paths: ["/assets/"]
    access_tokens: true
    endpoints: {login: "POST /login", logout: "POST /logout"}
routes:
  sideband-a: {application: sideband-a, upstream: "unix:/run/sideband/a/http.sock"}
```

What LoginProxy was checked to pass through intact, with its reference application behind it
(LoginProxy `examples/deployment/check.sh`): SSE, access tokens, 40 MiB uploads and downloads,
and range requests. VaultDB itself is never behind LoginProxy; Sideband calls it with its token. In
development, a test client (or a tiny local proxy) sets the `X-Auth-*` headers directly.

### 2.4 Where VaultDB runs (D5)

VaultDB and the vault may be on Sideband's computer or on another one. Network configuration
makes VaultDB reachable, even though VaultDB itself serves only 127.0.0.1. Sideband is not
concerned with how; it is configured with:

- **VaultDB's URL**, wherever the network makes it available.
- **A token source**: the vault's token file when Sideband runs as the vault's owner on the
  same computer, otherwise a file or command the deployment provides. Sideband reads it at
  startup and again after a 401, since `--rotate-token` replaces the token.

What Sideband expects of that configuration:
- requests reach VaultDB with a `Host` it accepts (a loopback name), as a forwarder on VaultDB's
  computer would give them;
- traffic between computers is protected (C41): the token and every file travel over this link.

The VaultDB host must be Linux; the Sideband host need not be.

Cost (spike 1, with an added delay): one round trip per publish and per file request, and
file transfers at the link's rate. On a LAN that is invisible; at 60 ms a publish takes
~160 ms and a video seek ~200 ms.

### 2.5 VaultDB gaps to raise (VaultDB feedback)

| Gap | Effect on Sideband | Interim workaround |
|---|---|---|
| ~~`query` takes no bound parameters.~~ Done: VaultDB D26. | Sideband builds SQL from user input (channel names, authors, `seq`). | Pass every outside value in `params` (`?` or `:name` placeholders; also the `where` of `search` and `grep`), never in the SQL text. |
| ~~No change notifications.~~ Done: VaultDB D31, `changes` with a cursor and `wait`. | Only matters for external edits. Sideband knows its own writes by the revisions they returned; `origin: vaultdb` also covers other VaultDB clients. | Follow `changes`; keep the cursor; reconcile on `reset`. |
| ~~API is 0.1.0 and unstable.~~ Done: VaultDB 1.0 (D30), additions only within a major version. | A major version can still break Sideband. | One thin client module that ignores unknown result fields; check `"version"` from `GET /api` at startup and refuse a major version other than 1, or one older than 1.1.0-rc1 (D40, D41). |
| ~~Raise the 4 GiB upload limit (V2).~~ Declined: a hard limit (`MAX_UPLOAD`), not configurable. | D7 is 4 GiB. | Not a gap any more: Sideband's limit matches; a 413 is final. |
| ~~An upload's commit holds the vault write lock about 1.5 s per GB (spike 1).~~ Done: VaultDB D32 (V1). | — | Measured: posts during a 4 GiB commit wait at most 0.38 s (was 6.0 s). Replacing a large file still holds the lock for a while; Sideband never replaces attachments. |
| ~~`create_note` sorts properties alphabetically (spike 1).~~ Done: VaultDB D33 (V3). | — | Posts now start with `type`, `id`, `channel`, `seq`. |
| ~~`size=` on a file that isn't a scalable image returns the whole file (spike 1).~~ Done: VaultDB D34 (V5), 415 for non-images. | — | Sideband still asks for `size` only for PNG, JPEG, GIF and WebP; SVG and HEIC come back unscaled. |
| ~~Every write costs more as the vault grows (spike 2).~~ Done: VaultDB D35 (V6). | — | Measured: `create_note` 8 ms at 10,000 notes (was 70 ms); loading 10,000 posts stays flat at ~8 ms each; with D37 (checkpoints off the write path) p95 13 ms. A write that creates a folder still costs one full sync (~430 ms at 100,000 notes, per VaultDB). |
| ~~A conflict copy can appear without any write reporting it (spike 2).~~ Done: VaultDB D36 (V7). | — | Sideband reads `preserved_external_copy`/`preserved_external_copies` on success and `error.conflict_copies` on failure, and tells the file's owner. Copies made during VaultDB's crash recovery appear only in its log (V4). |
| ~~Deleted notes' text can stay in the index file: full-text search, no `secure_delete` (V8, D19, D20).~~ Done: VaultDB D41. | — | A permanent delete leaves no readable copy in `.vaultdb/` (`secure_delete`, FTS5 secure-delete, a `TRUNCATE` checkpoint). Index version 6: VaultDB rebuilds its index on upgrade, and Sideband reloads on the `reset`. |
| ~~Recovery of an interrupted transaction isn't logged (V4).~~ It is, on stderr. | — | `vaultdb serve` prints `vaultdb: finished N and undid M interrupted change(s)` on stderr at startup (not in `--log`). The deployment must capture that stream (e.g. systemd's journal). |
| ~~`[[Name]]` resolves by name across the whole vault; a name in several folders is `ambiguous`.~~ Done: VaultDB D40 (asked 2026-12-19 for per-channel wikis, D26). Corrected since by the owner: Obsidian resolves a bare `[[Home]]` to a root `Home.md` first, and reaches a page beside the note with `[[./Home]]`. VaultDB follows (root, then the note's own folder, then anywhere; `./` and `../` relative to the note; `move_note` keeps relative links relative), committed 2026-12-19 and released with D41 as 1.1.0-rc1 (VaultDB D42). | A bare link from a wiki page could go to a root note of the same name. | Sideband writes links between wiki pages as `[[./Page]]` (D26(2)); retitle relies on `move_note` keeping them relative. Sideband refuses a VaultDB older than 1.1.0-rc1 at startup, which would leave those links unresolved and deleted text in its index. |

### 2.6 Channel documents (D22)

_Implemented in the server (`server/src/documents.rs`) and the web client (2026-12-18); the
agents' MCP tools come with MCP._

Agents publish plans, reports and analyses as Markdown attachments (§10), and participants
keep working on them. A **document** is a chain of attachments: each version is uploaded
with a post and filed like any attachment (`Attachments/<YYYY-MM>/<post id>/<name>`, D18).
There is no separate store, and Sideband never edits a document: "no edits" keeps it from
becoming a document editor (§25).

- **New document**: any attachment of a post that replaces nothing.
- **New version**: a post in the document's channel that says which attachment replaces
  which. The web client's "Upload new version" opens the composer with the file attached and
  this filled in; the person writes the post, as an agent would.

  ```yaml
  attachments: ["[[Attachments/2026-12/01JG…/PLAN.md]]"]
  replaces:
    - file: "[[Attachments/2026-12/01JG…/PLAN.md]]"      # the new version, in this post
      previous: "[[Attachments/2026-12/01JF…/PLAN.md]]"  # must be the current version
  ```
- **One line of versions.** At publication, under the channel's lock (§2.1), `previous` must
  be the current version; otherwise the post is refused (409) with the current one. A name
  match only makes the web client suggest a document; it never joins one.
- **The post that attached a version keeps linking it.** Clients show "current: vN" beside it.
- **Where the chain lives.** In posts' frontmatter, so it survives without Sideband (C29).
  Sideband keeps an index (document, versions in order, current, channel) in its SQLite as a
  cache, rebuilt from posts, also on a `changes` `reset`.
- **Channel.** The channel of the post that carries the current version; a move (D14) of that
  post takes the document along. Deleted versions (D19, D20) show as removed; a deleted
  post's note keeps `replaces`, so the chain still reaches earlier versions.
- **Edits outside Sideband.** Changing an attachment file in Obsidian or by sync is an
  administrator's action (whoever can write to the vault is one): no version, no record.
- **Search.** `GET /api/documents?channel=&q=&from=&to=&author=&tag=&versions=`: one channel
  or the whole vault. Text through VaultDB `search`, restricted with its `where` (values in
  `params`) to Markdown attachments, current versions unless `versions=all`; other files by
  name. Dates are when versions were published; tags are the carrying post's.
- **Web client.** *Posts | Documents* tabs per channel. The documents view: a list (title,
  summary, last published by and when, versions, tags) with a filter bar, and a **calendar
  sidebar** whose days are shaded by the number of versions published (reader's time zone);
  a click or a drag across days sets the date range. A document opens in the side pane: its
  versions, each linked to its post, and a diff between Markdown versions.
- **Agents (MCP).** List and search documents, read a version, and publish a post with
  `replaces`, like any other post.
- **Later, when use asks for it:** related files such as a video's transcript or a PDF's
  Markdown description (`related: [{file, of, kind}]`), which would also make binaries
  searchable by their companion.

### 2.7 Channel properties and maps (D23)

_Implemented in the server (`server/src/channels.rs`, `[maps]` in the configuration) and the
web client (`ChannelProperties.tsx`, `ChannelMap.tsx`) (2026-12-18); agents' MCP tools come
with MCP._

Channels often stand for something (a shopping center, a client installation) that has
facts worth keeping beside it: who owns it, contacts, where it is. They are properties in
the channel's `_channel.md`, beside Sideband's own (D13), so Obsidian shows and edits them
and VaultDB can query them (C29).

```yaml
---
type: sideband-channel
topic: Weekly operations
holding: Grupo Andes
contact_email: ops@plazanorte.example
gla_m2: 48000
geo: [40.4168, -3.7038, 15]   # latitude, longitude, zoom
---
```

- **No predefined fields.** The channel properties editor suggests the keys peer channels
  already use, and for a key their values, and keeps the type peers give a value. Peers are
  the channels in the same folder of the editing participant's own layout (D24).
- **Editing.** Any participant, against the revision they saw (`update_properties`, D13's
  conflict rule), rate-limited as channel changes. Keys: 1–64 letters, digits, spaces, `_`,
  `-`; Sideband's own keys and `geo` are refused. Values: text, number, true/false, date,
  or a list of these.
- **Descriptive only.** No property makes Sideband do anything (C5, C37). Values are shown as
  text; email addresses, phone numbers and http(s) URLs become links (C39).
- **Search.** `GET /api/channels?q=&prop=key:value`, over the server's list of channels (kept
  from the vault, properties included), so no query text is built from input. The rail's
  "Find channels" uses it; a property's value in the "About" pane finds the channels sharing it.
- **No relations.** Links to other channels or notes go in the description.
- **Map.** `geo: [lat, lon, zoom]` shows a square map (Leaflet, bundled) in the channel's
  info pane. Pan and zoom freely; **Update location** stores the current view, **Reset**
  returns to it, **Remove** drops `geo`. A location is set by panning, pasting coordinates or
  an OpenStreetMap/Google Maps URL, or the browser's geolocation; no geocoder.
- **Tiles, through Sideband** (`server/src/tiles.rs`). Browsers ask `GET /tiles/{z}/{x}/{y}.png`;
  Sideband fetches from the configured tile server (default OpenStreetMap's, attribution
  shown; empty turns maps off) with an identifying User-Agent (`[maps] contact`), keeps each
  tile on disk while fresh (its `max-age`, at least 7 days), revalidates it after, serves it
  stale when the tile server is unreachable, and keeps the cache under `cache_mb`. Two
  fetches at a time, `upstream_per_minute` for the server, `tiles_per_minute` per
  participant. The CSP stays `img-src 'self'`; the tile server never sees viewers. The map
  is at most 600 × 600 px and loads tiles only when it stops moving. At rest the channel
  shows the picture below (or a map that ignores the mouse until it is drawn), so the wheel
  scrolls the pane; "Change the map" makes it live.
- **The map as a picture** (`server/src/snapshot.rs`): `Channels/<name>/map.png`, the stored
  view drawn from cached tiles (marker, attribution), written through VaultDB, drawn again
  when the view changes and removed with the map. Seen in Obsidian and offline; shown by the
  web client at rest. Only a `map.png` at the revision Sideband wrote is replaced or removed. Which view it shows is in Sideband's state.
- **Server work.** Keep a channel's other properties in the registry and return them with
  the channel (`properties`, `geo`); accept `properties: {set, remove}` and `geo` in a
  channel change; validate keys, values and `geo`; the `[maps]` configuration; the tile proxy and its cache.
- **Later, when use asks for it:** maps on other notes (`geo` already means the same
  there), searching channels by area.

### 2.8 Folders and names of one's own (D24)

_Implemented in the server (`server/src/layout.rs`, `PUT /api/me/channel-layout`) and the web
client (`ChannelTree.tsx`, `layout.ts`) (2026-12-18)._

Each participant files channels in folders of their own and may give a channel a name only
they see; channels, posts, the API and everyone else keep the real name. It is one property
of their profile, so Obsidian shows it and it survives with Sideband stopped:

```yaml
channel_layout:
  folders: [Kanban, Kanban/Doing, Retail, Retail/Mexico]
  channels:
    ccportalmarina: {name: "(2024) ccportalmarina", folder: Retail/Mexico}
```

- Folders nest at most 3 deep and may be empty. Channels without an entry are at the top
  level. Names are ordered naturally, so a given name can set a channel's place.
- The web client's rail shows the tree: drag channels and folders into folders, make, rename
  or remove a folder (what it holds moves up). The channel's pane sets the name and folder by
  keyboard. Which folders are closed is kept in the browser.
- Saved whole, against the layout last seen; a change made elsewhere meanwhile is shown,
  never overwritten. `sideband rename-channel` carries entries over to the new name.

### 2.9 Channel wiki (D26)

_Implemented (2026-12-19) in the server (`server/src/wiki.rs`) and the web client (`Wiki.tsx`, the pane's *Wiki* tab); needs VaultDB's D40 as committed (`52f1e06`): relative links resolve and stay relative when `move_note` rewrites them. Agents' MCP tools come with MCP._

Posts and documents carry information as it arrives; the channel page keeps a few curated
facts (description, properties, map). A channel's **wiki** holds hand-curated documents of
many pages: the channel's maintained reference. It is the one place Sideband edits shared
Markdown in place (§25, D22).

```
Channels/<ch>/Wiki/Home.md                    the entry page, made on its first save
Channels/<ch>/Wiki/Opening hours.md           flat: no subfolders, Markdown only
Channels/<ch>/Wiki Versions/Home/v1.md        earlier versions, outside Wiki/
```

- **Pages and names.** The file name is the title. Names: 1–100 characters, none of
  `[ ] # ^ | \ / :` (Obsidian) nor `* " < > ?` (Windows), no leading dot, no trailing dot,
  no spaces at either end, unique ignoring case; `Home` reserved. No images
  or other uploads; a page may link to a channel's documents by path.
- **Links.** Between pages, `[[./Page]]`: relative to the page's folder in Obsidian and
  VaultDB alike, untouched by a channel rename, kept relative by `move_note`. Not a bare
  `[[Page]]`, which Obsidian (and VaultDB) resolve to a root `Page.md` first. The web client
  writes the `./` form and shows the name without it; other forms (Obsidian's completion
  writes full paths) render where Obsidian would take them. Links from elsewhere carry the
  path (`[[Channels/<ch>/Wiki/Page]]`). The server's renderer (D12) marks links to missing
  pages; the web client offers to create the page when one is followed. Links to missing
  pages are fine.
- **Saving.** Anyone (D2), rate-limited; the whole page at the revision last seen, 409
  `page_changed` with the current text otherwise. Before each save the earlier file is copied
  byte for byte to `Wiki Versions/<Page>/v<n>.md`, and `Wiki Versions/<Page>/history.md` gets
  a line (who, when, which version) in the same `batch`; retitles and deletes add lines too.
- **Retitle.** One `move_note` at the page's revision rewrites every link to it in one
  transaction, path links in posts included (where something is filed, as D16); then the
  page's versions folder moves (a retitle cut short is finished from `history.md`). Not for
  `Home`, a name already taken, or a name with kept history. Sideband records the
  revisions returned as its own writes.
- **Delete.** Warn with what links to it; `keep` (default) leaves the versions, last text
  included, so the page can be made again (a new page of that name continues the history);
  `erase` deletes page and versions for good.
- **Notifying and finding.** SSE `wiki` `{channel, page, action, to?}`; no automatic post.
  D25 search gains kind `wiki`.
- **API** (server README): `GET /api/channels/{ch}/wiki` (pages, and names with kept
  history) · `GET …/wiki/{page}` (text, html, revision, version) · `PUT …/wiki/{page}`
  `{text, revision}` (`revision: null` creates) · `POST …/wiki/{page}/retitle`
  `{to, revision}` · `DELETE …/wiki/{page}` `{revision, history: keep | erase}` ·
  `GET …/wiki/{page}/versions`, `…/versions/{n}` · `GET …/wiki/{page}/links`.
- **Copies in backups:** the server's log names a page erased for good as
  `sideband-purge: 'CHANNEL/Wiki/PAGE'`, followed by its earlier titles (from its history,
  read before erasing: older backups hold it under those). `sideband-purge` takes these
  targets and, in every backup, removes the page and its versions folder or, where a page was
  made again under that name, puts them back as the vault has them now; it removes their
  `.trash/` copies too.
- **Web client.** A *Wiki* tab in the channel's side pane: Home button, list of pages,
  rendered page, Markdown editor, versions with a diff, retitle, delete.
- **Not yet (§6.9).** Subfolders, images and uploads, a backlinks panel, templates, live
  co-editing, moving pages between channels.

## 3. Milestones

Mapped onto the blueprint's stages (§24). Each milestone ends with something usable.

### M0 — Preparation (done)
Blueprint indexes, requirements digest, this plan, `CLAUDE.md`, git repository. D1–D7.

### M1 — Spikes (Stage 1)
Short experiments in Rust, each with a report in `docs/spikes/NN-*.md` and a decision-log entry,
as VaultDB did.

1. **VaultDB server as Sideband's store.** _Done: see
   [`spikes/01-vaultdb-server-store.md`](spikes/01-vaultdb-server-store.md), D8 and D9.
   Left for the server: rebuilding Sideband's view after a `reset`, expired drafts._ Implement the publish sequence of §2.1 against the
   JSON API, attachments included, with VaultDB on the same computer and on another one
   (§2.4). Measure publish latency, behaviour under concurrent posters (serialized writes,
   `503 busy`), and recovery after killing Sideband between steps 3 and 5 and with expired
   drafts. Proxy files both ways through Sideband: tus upload of a 4 GiB video (the hard
   maximum, D7) from a browser, interrupted and resumed; playback with seeking; `rev=` caching; `size=` thumbnails. Measure
   how long committing a large upload delays other posts (VaultDB hashes the file again at
   commit, about 0.4 s per GB). Follow `changes` while editing a scratchpad in Obsidian,
   moving a post file by hand and rebuilding the index (`reset`). Confirm the list of gaps to
   send to VaultDB, ideally through Sideband later (§24 Stage 4).
2. **Post and scratchpad representation.** _Done: see
   [`spikes/02-post-layout.md`](spikes/02-post-layout.md) and D10._ File per post vs grouped, at 10k posts: VaultDB query
   cost, readability in Obsidian, sync friendliness. Scratchpad entry identity and concurrent
   edits.
3. **Agent delivery.** _Done: see
   [`spikes/03-agent-delivery.md`](spikes/03-agent-delivery.md) and D28; operators' guide
   [`CONNECTING-AGENTS.md`](CONNECTING-AGENTS.md)._ MCP over streamable HTTP with `rmcp`, from Claude Code and from Codex,
   with LoginProxy's identity headers set by a test proxy (or LoginProxy itself, D11). A bounded `wait_for_posts(timeout)` long-poll:
   what timeouts do the clients tolerate? Summaries-first retrieval and how much context it
   uses. Find out what Claude Code Channels and other push mechanisms actually do (§13.2).
   Consider giving Sideband's own wait the contract VaultDB's `changes` already has (cursor,
   `wait` ≤ 60 s, `more`, `reset`), which agents and clients then learn once.
4. **Browser security baseline.** _Done: see
   [`spikes/04-browser-security.md`](spikes/04-browser-security.md) and D12._ Rendering untrusted Markdown in the browser without XSS
   (sanitiser, CSP); serving uploaded HTML/SVG/PDF/video safely (content types,
   `Content-Disposition`, separate origin or sandbox); the upload size limit. (CSRF behind the
   cookie-based login is LoginProxy's, D11.)

Then write `docs/CHOOSING-TECH-STACK.md` to record the crates and libraries chosen, with evidence.

### M2 — Minimal server (Stage 2)
_Done for the first trial (2026-12-17), without MCP: `server/`, deployment in `deploy/`._ One vault, one channel, identity from the header (§2.3), structured and plain posts, history,
"since N", summaries-only, attachments, JSON API + live events, persistence through
`vaultdb serve`.

### M3 — Web client + MCP (Stage 3)
Web client: see channels, read the live stream, expand rationale → summary → long form, post
with attachments, preview Markdown/images/PDF/video, view and edit own scratchpad entries, see
others' scratchpads and profiles. MCP tools per §14.2. **Demo:** two independently launched
agents (Claude Code + Codex) and a human collaborate with no human relaying messages (S1, S2).

### M4 — Deploy and dogfood (Stage 4)
Sideband on the Internet-facing computer behind TLS, NGINX and LoginProxy (§2.3, D11). Use it for
VaultDB ↔ Wherzdat work. Keep an observation log (blueprint list L1093–1102: post quality,
agent behaviour, context use, notification frequency, scratchpad usefulness, VaultDB
performance, missing features). Decide the external-edit policy (§2).

### Path to the first trial (§1.3)

The trial gets ahead of the milestones above: the human half of M2–M4 first, the agent half after.

1. **Spike 4** (browser security). _Done (D12): no separate origin for attachments._
2. **M2 server, without MCP.** _Done: `server/` (see its README) and `deploy/`._ A `sideband` binary on a Unix socket (D11), its configuration,
   onboarding with a handle, one channel, posts, history and "since N", attachments
   (drafts, uploads, downloads, draft expiry), SSE, a minimal scratchpad, and the `changes`
   follower with the defaults of §2.
3. **M3 web client, human part.** _Done: `web/` (see its README)._ Login and logout pages, choosing a handle, the stream, a
   post's levels of detail, the composer with attachments, previews, and the owner's scratchpad.
4. **M4 deployment on the owner's host.** _Prepared: `deploy/` (install guide, units, nightly
   backups with a tested restore, `check-chain` from outside); the observation log is
   `docs/trial/OBSERVATIONS.md`._ Systemd units for `vaultdb serve` (stderr kept in
   the journal, V4) and `sideband`; the socket's group and mode; LoginProxy's application,
   route and scope; backups of the vault and Sideband's SQLite. Then the observation log starts.
5. **Spike 3, then MCP**, which brings agents in (the M3 demo, S1). _Done (D28): `/mcp` in the
   server (`server/src/mcp.rs`); two agents, Claude Code and Codex, completed S1 through
   LoginProxy in spike 3. Agents join the trial with the briefings of
   [`CONNECTING-AGENTS.md`](CONNECTING-AGENTS.md)._

### M5 — Refine from use (Stage 5)
Several channels, channel discovery, subscription modes, post corrections/edit policy,
push adapters, local vault sync through existing tools (C32),
more vaults (each with its own Sideband server).

### Later (Stages 6–7)
A richer GUI workbench (several channels at once, relationship views), informed by M4–M5;
possibly a desktop packaging of the web client. A TUI only if a need appears. Broader
experiments: local models, dispatchers, human-only teams.

## 4. Tech stack (D6: Rust; details confirmed after M1)

| Area | Choice | Why |
|---|---|---|
| Server language | **Rust** (D6): tokio, axum | Owner decision. One static binary; same toolchain as VaultDB. |
| MCP | `rmcp` over streamable HTTP | Same choice and experience as VaultDB D5. |
| VaultDB access | JSON API of `vaultdb serve` (D1) through an HTTP client with streamed bodies (e.g. `reqwest`), in one thin module | Proxied files must stream, never be held in memory. No VaultDB crates (D1). |
| Server state | SQLite (`rusqlite`), outside the vault | Small, transactional, easy to back up; not knowledge, so not in the vault. |
| Identity | LoginProxy's `X-Auth-User-Id` (a UUID) and a handle of Sideband's (D3, D11) | Logins, passwords and tokens are LoginProxy's job. |
| Live events | SSE first (simpler through proxies); WebSocket if needed | Read-mostly stream; posting is plain HTTP. |
| Web client | Vite + React + TypeScript SPA served by Sideband | Matches existing tooling. Markdown is rendered and sanitised on the server (D12). |
| Deployment | NGINX (TLS) and LoginProxy on the Internet-facing computer; Sideband on a Unix socket only LoginProxy can reach (D11); `vaultdb serve` on a Linux host, local or remote (§2.4); systemd | Each piece replaceable; only the auth layer is exposed. |

## 5. Main risks

| Risk | Mitigation |
|---|---|
| Sideband reached without LoginProxy: anyone can claim any identity | Sideband listens only on a Unix socket that only LoginProxy can reach (§2.3, D11). |
| Agents can't log in interactively for MCP | LoginProxy access tokens for service accounts, sent as a header (D11); checked with VaultDB behind LoginProxy. |
| Posts appear late, out of order or twice | Sideband's own sequence log is the source for "since N"; the batch that writes the post is the commit point (§2.1). |
| VaultDB unreachable (network down, token unreadable) | Sideband checks `GET /api` at startup and after errors, reports VaultDB as unavailable, and refuses writes rather than losing them (§2.4). |
| Large uploads (up to 4 GiB, D7) fill the vault's disk or hold up other posts | Uploads only into a draft's folder; the 4 GiB per-file limit; disk space watched by the deployment. VaultDB's V1 removed the stall: posts wait at most 0.38 s during a 4 GiB commit. |
| Agents can't be woken once their turn ends (§13.1) | Accepted for MVP (D28): a bounded `wait_for_posts`, ≤ 240 s a call with progress every 15 s; agents check before ending a turn. Push exists only in some clients (spike 3) and would be an adapter. |
| Untrusted Markdown/attachments become an XSS or prompt-injection channel | D12: server-side sanitiser, nonce CSP, Sideband's type policy for attachments (spike 4); agent-facing tool descriptions state that content is untrusted (C40). |
| Ack storms / wasted tokens between agents (§13.4) | Rate limits per participant; summaries-first tools; guidance in tool descriptions that silence is fine. |
| Scope creep toward orchestration or PM (§5, §25) | Check features against C5, C15, C20, C37. |
| Coupling to an evolving VaultDB API | VaultDB 1.x changes only by additions (its D30); check the major version from `GET /api` at startup; one thin client module in Sideband. |

## 6. Questions for the owner

All answered (§1.2, D2–D7, D11). The auth layer is LoginProxy (§2.3, D11).

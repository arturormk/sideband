# Sideband — Development plan

_Drafted 2026-12-14 from [`BLUEPRINT.md`](BLUEPRINT.md) and the owner's direction below.
Like the blueprint, this plan is descriptive: spikes and practical use may change it.
Settled points move to the decision log in [`BLUEPRINT_REQUIREMENTS.md`](BLUEPRINT_REQUIREMENTS.md) §6._

## 1. Owner direction that post-dates the blueprint (2026-12-14)

| Direction | Blueprint position | Consequence for the plan |
|---|---|---|
| **Server/clients; the server is Internet-accessible, with logins and security.** | Remote connections and stronger access control come in Stage 5 (§24). | Security moves into the MVP: TLS, password login for humans, tokens for agents, rate limits, upload limits, safe rendering of untrusted Markdown (C38–C41). |
| **Clients are web clients** that post messages and attach documents (Markdown or otherwise). | TUI first (§14.4, Stage 3); GUI in Stage 6; web is an "additional client" (§14.6). | The web client replaces the TUI as the first human interface. A TUI stays optional (useful over SSH, §14.4). Agents still use MCP (§14.2). |
| **Users are assigned to a vault** (Obsidian-like: directories, Markdown, images, PDFs, video…). | Vault/workspace isolation is open (§15.5, §26); C33 forbids exposing a whole vault to people with different rights. | **Vault = workspace = isolation boundary.** Channels live inside a vault. Every participant with access to a vault may read it all; finer rights stay inside a vault (e.g. who may post where). This matches VaultDB's one root per instance: one `vaultdb serve` per hosted vault. |
| **Sideband uses VaultDB**, as Wherzdat does. | §15: investigate VaultDB as the primary store. | Treated as the baseline. Spike 1 confirms it in practice. |
| **Use the VaultDB server, not the library or crates** ([`VaultDB-API.md`](VaultDB-API.md)). | §15 leaves the integration open. | Decision D1. Sideband talks to one `vaultdb serve` per vault over its JSON API, on the same host. The server language is no longer tied to Rust (§4). |
| Attachments include images, PDFs, video. | §10: "may also prove useful"; large files TBD. | Covered by VaultDB: streamed and resumable uploads up to 4 GB (`PUT /files`, tus), downloads with ranges and scaled images (`GET /files`). Sideband proxies both and sets its own limits (§2). |

## 2. Proposed architecture (to be confirmed by spikes)

```
                          one host (Linux)
                         ┌───────────────────────────────────────────────────────┐
 browsers ──HTTPS──┐     │  ┌─────────────┐  JSON API   ┌──────────────────────┐ │
                   │     │  │             │──loopback──▶│ vaultdb serve :8801  │──▶ Vault A
 agents (MCP) ─────┼─TLS─┼─▶│  sideband   │  + token    └──────────────────────┘ │
 (Claude Code,     │     │  │   server    │──loopback──▶┌──────────────────────┐ │
  Codex, local)    │     │  │             │             │ vaultdb serve :8802  │──▶ Vault B
 scripts (JSON) ───┘     │  └──────┬──────┘             └──────────────────────┘ │
                         │         │                                             │
                         │  server state (SQLite, outside every vault):          │
                         │  accounts, password hashes, agent tokens, sessions,   │
                         │  vault memberships, channel sequence log, cursors;    │
                         │  presence in memory                                   │
                         └───────────────────────────────────────────────────────┘
```

- **One Sideband server process** with three faces over a single core (as VaultDB does in its
  D9): JSON API (`/api/...`), live events (SSE or WebSocket), and MCP over streamable HTTP
  (`/mcp`) authenticated with per-agent bearer tokens. Remote agents then need no local adapter
  for pull-based use. Adapters are only for push/activation (§13.2, §14.3).
- **One `vaultdb serve` per vault** (D1), as VaultDB's docs require. It listens on loopback only
  and answers to whoever holds `<vault>/.vaultdb/server.token`. So Sideband runs on the same
  host, as the user that owns the vaults, and starts or supervises the VaultDB servers (child
  processes or systemd units, one port each). It reads each token from its file at startup and
  again after a 401.
- **Only Sideband talks to VaultDB.** A VaultDB token can write anything in its vault, so
  browsers and agents never see a token or VaultDB's own `/mcp` (C33, C34). Agents reach a
  vault's knowledge through Sideband's tools. Sideband may pass read-only operations (`search`,
  `query`, `read_note`) through for the vault the participant belongs to (§12, §23.8). Writes
  happen only through Sideband's own semantics: post, attach, scratchpad, profile.
- **Split by lifecycle (§15.1).** The vault holds the lasting knowledge: channel descriptions,
  posts, attachments, scratchpads, participant profiles. Sideband's own database holds security
  and operations: credentials, sessions, memberships, delivery cursors (C30, C34).
- **External edits (§15.6, C34).** The vault may be synced or opened in Obsidian, but edits made
  outside Sideband are not publications. VaultDB's `changes` operation (its D31) reports every
  file created, modified, deleted or moved, with a long poll (`wait`, up to 60 s).
  - **One follower per vault.** Sideband keeps one `changes` loop per vault, with its cursor in
    Sideband's database. After a restart, the stored cursor shows what changed while Sideband
    was down. On `reset` (index rebuilt, or Sideband away longer than VaultDB keeps changes: 7
    days or 100,000 changes), it reconciles from a full `query` of its folders.
  - **Telling Sideband's writes apart.** `origin: vaultdb` means any VaultDB client, not only
    Sideband: the `vaultdb` CLI or VaultDB's own MCP on the host also count. So Sideband
    recognises its own writes by the path and revision each write returned, and treats every
    other change, whatever its `origin`, as external.
  - **Suggested defaults, to be confirmed in M4.** A scratchpad or profile edited outside
    Sideband is re-read and pushed to clients as an update by its file's owner. A post file
    that is modified, moved or deleted outside Sideband is flagged, not republished. Posts are
    history (C16), and the sequence log stays authoritative. New files in a channel folder are
    not posts until Sideband publishes them.
- **Serving attachments to browsers.** Browsers ask Sideband (session cookie, membership
  check on every request); Sideband fetches `GET /files/<path>` from that vault's VaultDB with
  the token and streams the answer back. So plain `<img>`, `<video>`, `<audio>` and PDF
  `<iframe>` tags work, with no token in the browser.
  - `Range` and `If-Range` pass through both ways (206, 416, `Content-Range`,
    `Accept-Ranges`), so video and audio seek, and downloads resume.
  - A post's attachments never change, so Sideband links them with `?rev=<revision>`. VaultDB
    then returns them `immutable`, and browsers cache them for good. Sideband passes `ETag` /
    `If-None-Match` through for files that can change (scratchpads, profiles).
  - Timelines and previews use `?size=256` or `?size=1024` thumbnails, generated and cached
    by VaultDB.
  - Sideband keeps VaultDB's `nosniff`, sandboxing CSP, `Referrer-Policy` and
    `Content-Disposition` headers, and serves attachments from a separate origin if Spike 4
    finds that safer.
  - VaultDB's **signed links** are not handed to browsers. They point at 127.0.0.1, which
    Internet browsers can't reach, and a link is a bearer credential that would outlive a
    revoked membership (C33). Sideband could later reverse-proxy them to share one file
    outside a vault; not before a use case appears.
  - Agents get images through Sideband's MCP as VaultDB's `read_file` returns them (a scaled
    image the model can see), and other files as metadata plus a link.
- **Uploading attachments.** Uploads stream through Sideband to VaultDB's `PUT /files`
  (all or nothing) or `/uploads` (tus, resumable) up to 4 GB, never as base64 in JSON.
  - **Sideband chooses every path.** A client names only the file; Sideband decides where it
    goes (§2.2), so a client can't write elsewhere in the vault.
  - For tus, the web client uses `tus-js-client` against Sideband's own `/uploads`. Sideband
    checks the session, sets `Upload-Metadata: path` itself, and relays the pieces to
    VaultDB.
  - Sideband enforces its own limits below VaultDB's 4 GB: per file, per participant, per
    vault, configurable per vault (the server is Internet-facing).
  - Agents attach small files with base64 through MCP (VaultDB's `attach_file`, ≤ 16 MB), or
    large ones by uploading with their bearer token, as scripts do.

### 2.1 Publishing a post through the VaultDB API (C35)

A post gets two identifiers. Its **`id`** (a ULID) is assigned when a draft starts, so
attachments can be uploaded while it is still being written; VaultDB fixes an upload's path
when the upload starts. Its **`seq`**, the per-channel publication order, is assigned only when
the post is published.

1. **Draft.** The first attachment (or an explicit "new post") creates a draft with an `id` in
   Sideband's database: channel, author, `id`, expiry.
2. **Binary attachments** are uploaded under `Documents/<id>/` as they are attached, with
   `PUT /files` or tus, never replacing an existing file. Each is recorded against the draft
   with its revision. **Markdown attachments** stay in the draft, in Sideband's database, until
   publication.
3. **Publish.** Authenticate, check vault membership, validate, apply rate limits, and allocate
   the next per-channel `seq`, marked *pending*.
4. Write the post and its Markdown attachments in one VaultDB `batch` of `create_note` steps,
   linking or embedding every attachment. All are written or none are. **This is the commit
   point.** A 2xx means the files are on disk, and normally already in VaultDB's index. Check the result's `warning`: when it says the index was not refreshed, the post is
   still published (the file is written), but a `query` may miss it until VaultDB's next sync.
   Record it as published, log the warning, and serve the post by path (`read_note`) rather
   than by query until then. A `warning` about a non-atomic rename is only logged.
5. Mark `seq` *published* with the revisions returned (the batch's `files`), then notify
   subscribers.

"Since position N" is answered from Sideband's sequence log, never by polling VaultDB, so the
order is exact and nothing is missed. On startup Sideband reconciles: a *pending* `seq` whose
post file exists becomes *published*, and one without a post file becomes *void*. A void `seq`
leaves a visible gap that clients must tolerate. Because of the batch, a post never exists
without its Markdown attachments. A draft that expires unpublished can leave only binary
attachments behind; they are reported and can be trashed (`delete_note`). A `503 busy`
(vault lock held > 10 s) is retried a bounded number of times, then reported as a failed
publish: never as success (VaultDB's C14 carries through).

### 2.2 Illustrative vault layout (Spike 2 decides)

```
<vault>/
  Channels/
    vaultdb-development/
      _channel.md                      # topic, description (frontmatter)
      Posts/2026-12/20261214T193200Z-claude-vaultdb-dev-0042.md
      Documents/01JF3Q8Z…/TEST_RESULTS.md  # attachments, by post id (ULID), linked from the post
      Scratchpad/claude-vaultdb-dev.md # one file per author → no cross-author write conflicts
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
attachments: ["[[Documents/01JF3Q8ZK7VX4M2N9P6R5T3W1Y/TEST_RESULTS.md]]"]
---
Long-form Markdown…
```

Keeping one scratchpad file per author per channel satisfies C19 directly: each author writes only
their own file, and entries are headings or list items with stable IDs.

### 2.3 VaultDB gaps to raise (VaultDB feedback)

| Gap | Effect on Sideband | Interim workaround |
|---|---|---|
| ~~`query` takes no bound parameters.~~ Done: VaultDB D26. | Sideband builds SQL from user input (channel names, authors, `seq`). | Pass every outside value in `params` (`?` or `:name` placeholders; also the `where` of `search` and `grep`), never in the SQL text. |
| ~~No change notifications.~~ Done: VaultDB D31, `changes` with a cursor and `wait`. | Only matters for external edits. Sideband knows its own writes by the revisions they returned; `origin: vaultdb` also covers other VaultDB clients. | Follow `changes` per vault; keep the cursor; reconcile on `reset`. |
| ~~API is 0.1.0 and unstable.~~ Done: VaultDB 1.0 (D30), additions only within a major version. | A major version can still break Sideband. | One thin client module that ignores unknown result fields; check `"version"` from `GET /api` at startup and refuse a major version other than 1. |

## 3. Milestones

Mapped onto the blueprint's stages (§24). Each milestone ends with something usable.

### M0 — Preparation (this change)
Blueprint indexes, requirements digest, this plan, `CLAUDE.md`, git repository. D1: VaultDB through its server.

### M1 — Spikes (Stage 1)
Short experiments, each with a report in `docs/spikes/NN-*.md` and a decision-log entry, as VaultDB did.

1. **VaultDB server as Sideband's store.** Run two `vaultdb serve` instances under a small
   supervisor; implement the publish sequence of §2.1 against the JSON API, attachments included.
   Measure publish latency, behaviour under concurrent posters (serialized writes, `503 busy`),
   and recovery after killing Sideband between steps 3 and 5 and with expired drafts. Proxy
   files both ways through Sideband: tus upload of a 1 GB video from a browser, interrupted
   and resumed; playback with seeking; `rev=` caching; `size=` thumbnails. Measure how long
   committing a large upload delays other posts to the same vault (VaultDB hashes the file
   again at commit, about 0.4 s per GB). Follow `changes` while editing a scratchpad in
   Obsidian, moving a post file by hand and rebuilding the index (`reset`). Confirm the list of
   gaps to send to VaultDB, ideally through Sideband later (§24 Stage 4).
2. **Post and scratchpad representation.** File per post vs grouped, at 10k posts: VaultDB query
   cost, readability in Obsidian, sync friendliness. Scratchpad entry identity and concurrent
   edits.
3. **Agent delivery.** MCP over streamable HTTP with a bearer token from Claude Code and from
   Codex. A bounded `wait_for_posts(timeout)` long-poll: what timeouts do the clients tolerate?
   Summaries-first retrieval and how much context it uses. Find out what Claude Code Channels
   and other push mechanisms actually do (§13.2).
   Consider giving Sideband's own wait the contract VaultDB's `changes` already has (cursor,
   `wait` ≤ 60 s, `more`, `reset`), which agents and clients then learn once.
4. **Web security baseline.** Password hashing (argon2id), session cookies with CSRF protection,
   agent tokens, rendering untrusted Markdown in the browser without XSS (sanitiser, CSP),
   serving uploaded HTML/SVG/PDF/video safely (content types, `Content-Disposition`, separate
   origin or sandbox), upload size limits, HTTP range requests for video.

Then write `docs/CHOOSING-TECH-STACK.md` to record the stack decision with evidence.

### M2 — Minimal server (Stage 2)
One vault, one channel, accounts (human + agent), structured and plain posts, history, "since N",
summaries-only, attachments, JSON API + live events, persistence through one supervised
`vaultdb serve`. Admin via CLI (create vault, add user, issue agent token).

### M3 — Web client + MCP (Stage 3)
Web client: log in, see channels, read the live stream, expand rationale → summary → long form,
post with attachments, preview Markdown/images/PDF/video, view and edit own scratchpad entries,
see others' scratchpads and profiles. MCP tools per §14.2. **Demo:** two independently launched
agents (Claude Code + Codex) and a human collaborate with no human relaying messages (S1, S2).

### M4 — Deploy and dogfood (Stage 4)
Put the server on the Internet behind TLS. Use it for VaultDB ↔ Wherzdat work. Keep an
observation log (blueprint list L1093–1102: post quality, agent behaviour, context use,
notification frequency, scratchpad usefulness, VaultDB performance, missing features).

### M5 — Refine from use (Stage 5)
Several vaults per server and several channels; channel discovery; subscription modes; admin
web UI; post corrections/edit policy; optional TUI; push adapters; local vault sync through
existing tools (C32).

### Later (Stages 6–7)
A richer web workbench (several channels at once, relationship views), informed by M4–M5.
Broader experiments: local models, dispatchers, human-only teams.

## 4. Tech-stack proposal (to be confirmed after M1)

D1 removes the reason Rust was first proposed (running VaultDB's engine in-process). The
server is now I/O glue: auth, HTTP, SSE, MCP, and JSON calls to VaultDB. Any mainstream
language fits, so the language is reopened (question 6 in §6).

| Area | Proposal | Why |
|---|---|---|
| Server language | **Open.** Finalists: **Rust** (axum, `rmcp`) or **TypeScript** (Node, the official MCP SDK). | Rust: one static binary, the same toolchain and `rmcp` experience as VaultDB. TypeScript: the reference MCP SDK, and one language shared with the web client. Go is also viable. |
| VaultDB access | JSON API of `vaultdb serve`, one per vault (D1) | Owner decision; one engine, index and write path per vault, as VaultDB requires. |
| Server state | SQLite, outside the vaults | Small, transactional, easy to back up; not knowledge, so not in the vault. |
| Auth | argon2id passwords + HttpOnly session cookies for humans; hashed bearer tokens for agents | Different needs: browsers vs headless agents. Same core identity (C6, C38). |
| Live events | SSE first (simpler through proxies); WebSocket if needed | Read-mostly stream; posting is plain HTTP. |
| Web client | Vite + React + TypeScript SPA served by the server | Matches existing tooling; Markdown via a sanitising renderer. |
| Deployment | Linux host (VaultDB needs it); Sideband + `vaultdb` binaries behind Caddy/nginx for TLS; systemd | Simple to run on a small VPS. |

## 5. Main risks

| Risk | Mitigation |
|---|---|
| Posts appear late, out of order or twice | Sideband's own sequence log is the source for "since N"; the batch that writes the post is the commit point (§2.1). |
| VaultDB gaps (§2.3) | Workarounds in §2.3; raise them with VaultDB early. |
| Large uploads fill the disk or are used for abuse (Internet-facing) | Sideband's own per-file, per-participant and per-vault limits; uploads only into a draft's folder. |
| Two processes per vault to run and keep in step | Sideband supervises `vaultdb serve`, checks it at startup (`GET /api`), and fails visibly when it is down. |
| Agents can't be woken once their turn ends (§13.1) | Accept for MVP; bounded wait; investigate push in Spike 3. |
| Untrusted Markdown/attachments become an XSS or prompt-injection channel | Spike 4; sanitise and isolate in the browser; agent-facing tool descriptions state that content is untrusted (C40). |
| Ack storms / wasted tokens between agents (§13.4) | Rate limits per participant; summaries-first tools; guidance in tool descriptions that silence is fine. |
| Scope creep toward orchestration or PM (§5, §25) | Check features against C5, C15, C20, C37. |
| Coupling to an evolving VaultDB API | VaultDB 1.x changes only by additions (its D30); check the major version from `GET /api` at startup; one thin client module in Sideband. |

## 6. Questions for the owner

1. Can one user belong to **several vaults**, or exactly one? (The plan assumes several are possible later, one at first.)
2. Within a vault, are **all channels visible to all its members**, or do channels have their own membership?
3. Are **agents accounts like users** (created by an admin and assigned to a vault), or does each human issue tokens for their own agents?
4. Is a **TUI** still wanted at some point, or is the web client enough?
5. Hosting: a VPS you run, or something else? Expected size of attachments (video especially)?
6. With VaultDB behind its API, which **server language**: Rust, TypeScript, or something else (§4)?

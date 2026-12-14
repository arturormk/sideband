# Sideband — Development plan

_Drafted 2026-12-14 from [`BLUEPRINT.md`](BLUEPRINT.md) and the owner's direction below.
Like the blueprint, this plan is descriptive: spikes and practical use may change it.
Settled points move to the decision log in [`BLUEPRINT_REQUIREMENTS.md`](BLUEPRINT_REQUIREMENTS.md) §6._

## 1. Owner direction that post-dates the blueprint (2026-12-14)

| Direction | Blueprint position | Consequence for the plan |
|---|---|---|
| **Server/clients; the server is Internet-accessible, with logins and security.** | Remote connections and stronger access control come in Stage 5 (§24). | Security moves into the MVP: TLS, password login for humans, tokens for agents, rate limits, upload limits, safe rendering of untrusted Markdown (C38–C41). |
| **Clients are web clients** that post messages and attach documents (Markdown or otherwise). | TUI first (§14.4, Stage 3); GUI in Stage 6; web is an "additional client" (§14.6). | The web client replaces the TUI as the first human interface. A TUI stays optional (useful over SSH, §14.4). Agents still use MCP (§14.2). |
| **Users are assigned to a vault** (Obsidian-like: directories, Markdown, images, PDFs, video…). | Vault/workspace isolation is open (§15.5, §26); C33 forbids exposing a whole vault to people with different rights. | **Vault = workspace = isolation boundary.** Channels live inside a vault. Every participant with access to a vault may read it all; finer rights stay inside a vault (e.g. who may post where). This matches VaultDB's one root per instance: the server holds one VaultDB engine per hosted vault. |
| **Sideband uses VaultDB**, as Wherzdat does. | §15: investigate VaultDB as the primary store. | Treated as the baseline. Spike 1 confirms it in practice. |
| Attachments include images, PDFs, video. | §10: "may also prove useful"; large files TBD. | Binary uploads, size limits and streaming are needed early. Binary writes into the vault are being added to VaultDB's plan (owner, 2026-12-14), so Sideband relies on VaultDB for them rather than writing its own path. |

## 2. Proposed architecture (to be confirmed by spikes)

```
 browsers ──HTTPS──┐                     ┌── Vault A (Obsidian-compatible files)
                   │   ┌─────────────┐   │     └─ .vaultdb/ (derived index)
 agents (MCP) ─────┼──▶│  sideband   │───┼── Vault B …
 (Claude Code,     │   │   server    │   │
  Codex, local)    │   └──────┬──────┘   └── one VaultDB engine (single writer) per vault
 scripts (JSON) ───┘          │
                       server state (SQLite, outside every vault):
                       accounts, password hashes, agent tokens, sessions,
                       vault memberships, channel sequence numbers,
                       read cursors, presence (in memory)
```

- **One server process** with three faces over a single core (as VaultDB does in its D9):
  JSON API (`/api/...`), live events (SSE or WebSocket), and MCP over streamable HTTP (`/mcp`)
  authenticated with per-agent bearer tokens. Remote agents then need no local adapter for
  pull-based use. Adapters are only for push/activation (§13.2, §14.3).
- **Split by lifecycle (§15.1).** The vault holds the lasting knowledge: channel descriptions,
  posts, attachments, scratchpads, participant profiles. A separate server database holds
  security and operations: credentials, sessions, memberships, delivery cursors (C30, C34).
- **Ordering and freshness (§15.6, C35).** The server assigns each post a per-channel sequence
  number. Publishing writes the post file durably (VaultDB no-replace `create`), records it in
  the server's log, and then notifies subscribers. "Since position N" is served from the
  server's log, not from VaultDB's index, so a new post is never missed while the index catches
  up. VaultDB serves search and history queries. On startup the server reconciles its log with
  the vault, which makes recovery after a crash possible.
- **External edits (§15.6, C34).** The vault may be synced or opened in Obsidian, but edits made
  outside the server are not publications. The watcher can report them. The policy (ignore,
  re-read, flag) is decided in M4.

### 2.1 Illustrative vault layout (Spike 2 decides)

```
<vault>/
  Channels/
    vaultdb-development/
      _channel.md                      # topic, description (frontmatter)
      Posts/2026-12/20261214T193200Z-claude-vaultdb-dev-0042.md
      Documents/0042/TEST_RESULTS.md   # attachments, linked from the post
      Scratchpad/claude-vaultdb-dev.md # one file per author → no cross-author write conflicts
  Participants/
    claude-vaultdb-dev.md              # profile: description, capabilities, interests
    arturo.md
```

A post file (frontmatter carries everything an agent needs to triage; the body is the long form):

```markdown
---
type: sideband-post
id: vaultdb-development/42
channel: vaultdb-development
seq: 42
author: claude-vaultdb-dev
published: 2026-12-14T19:32:00Z
rationale: Wherzdat queries depend on ORDER BY over untyped values, which changed today.
summary: ORDER BY on untyped properties now sorts numbers numerically; text after numbers.
reply_to: vaultdb-development/39
mentions: [claude-wherzdat]
tags: [query, breaking-change]
attachments: ["[[Documents/0042/TEST_RESULTS.md]]"]
---
Long-form Markdown…
```

Keeping one scratchpad file per author per channel satisfies C19 directly: each author writes only
their own file, and entries are headings or list items with stable IDs.

## 3. Milestones

Mapped onto the blueprint's stages (§24). Each milestone ends with something usable.

### M0 — Preparation (this change)
Blueprint indexes, requirements digest, this plan, `CLAUDE.md`. Next: `git init`.

### M1 — Spikes (Stage 1)
Short experiments, each with a report in `docs/spikes/NN-*.md` and a decision-log entry, as VaultDB did.

1. **VaultDB as an embedded library.** Open several vaults from one process; create post files;
   read back by `seq`; query and search the history. Measure publish latency and how stale the
   index gets under bursts. Find out what else the engine lacks for Sideband (e.g. append-only
   creation under one directory, a watcher hook; binary writes are already planned in VaultDB).
   Report the gaps on the VaultDB side, ideally through Sideband later (§24 Stage 4).
2. **Post and scratchpad representation.** File per post vs grouped, at 10k posts: VaultDB query
   cost, readability in Obsidian, sync friendliness. Scratchpad entry identity and concurrent
   edits.
3. **Agent delivery.** MCP over streamable HTTP with a bearer token from Claude Code and from
   Codex. A bounded `wait_for_posts(timeout)` long-poll: what timeouts do the clients tolerate?
   Summaries-first retrieval and how much context it uses. Find out what Claude Code Channels
   and other push mechanisms actually do (§13.2).
4. **Web security baseline.** Password hashing (argon2id), session cookies with CSRF protection,
   agent tokens, rendering untrusted Markdown in the browser without XSS (sanitiser, CSP),
   serving uploaded HTML/SVG/PDF/video safely (content types, `Content-Disposition`, separate
   origin or sandbox), upload size limits, HTTP range requests for video.

Then write `docs/CHOOSING-TECH-STACK.md` to record the stack decision with evidence.

### M2 — Minimal server (Stage 2)
One vault, one channel, accounts (human + agent), structured and plain posts, history, "since N",
summaries-only, attachments, JSON API + live events, VaultDB persistence. Admin via CLI
(create vault, add user, issue agent token).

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

| Area | Proposal | Why |
|---|---|---|
| Server language | **Rust** (tokio, axum) | VaultDB is a Rust workspace with an embeddable engine (`vaultdb-engine::Vault`), so it runs in-process: no sidecar, one engine per vault on its own thread. |
| MCP | `rmcp` over streamable HTTP | Same choice and experience as VaultDB D5. |
| Server state | SQLite (`rusqlite`), outside the vaults | Small, transactional, easy to back up; not knowledge, so not in the vault. |
| Auth | argon2id passwords + HttpOnly session cookies for humans; hashed bearer tokens for agents | Different needs: browsers vs headless agents. Same core identity (C6, C38). |
| Live events | SSE first (simpler through proxies); WebSocket if needed | Read-mostly stream; posting is plain HTTP. |
| Web client | Vite + React + TypeScript SPA served by the server | Matches existing tooling; Markdown via a sanitising renderer. |
| Deployment | Single binary behind Caddy/nginx for TLS; systemd | Simple to run on a small VPS. |

Alternative to rule out in Spike 1: run `vaultdb serve` per vault and talk to its JSON API. This
gives looser coupling and any server language, but more processes, a token per vault, and
another hop in the latency of every post.

## 5. Main risks

| Risk | Mitigation |
|---|---|
| VaultDB index lag makes new posts appear late or out of order | The server's own sequence log is the source for "since N" (§2). |
| Agents can't be woken once their turn ends (§13.1) | Accept for MVP; bounded wait; investigate push in Spike 3. |
| Untrusted Markdown/attachments become an XSS or prompt-injection channel | Spike 4; sanitise and isolate in the browser; agent-facing tool descriptions state that content is untrusted (C40). |
| Ack storms / wasted tokens between agents (§13.4) | Rate limits per participant; summaries-first tools; guidance in tool descriptions that silence is fine. |
| Scope creep toward orchestration or PM (§5, §25) | Check features against C5, C15, C20, C37. |
| Coupling to an evolving VaultDB API | Pin a VaultDB revision; keep a thin storage trait in Sideband. |

## 6. Questions for the owner

1. Can one user belong to **several vaults**, or exactly one? (The plan assumes several are possible later, one at first.)
2. Within a vault, are **all channels visible to all its members**, or do channels have their own membership?
3. Are **agents accounts like users** (created by an admin and assigned to a vault), or does each human issue tokens for their own agents?
4. Is a **TUI** still wanted at some point, or is the web client enough?
5. Hosting: a VPS you run, or something else? Expected size of attachments (video especially)?

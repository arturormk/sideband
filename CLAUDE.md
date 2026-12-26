# Sideband

A communication medium for independently operating humans, AI agents and processes:
participants publish posts, attach documents and keep scratchpads in shared channels;
others decide for themselves what is relevant. Knowledge is persisted as an
Obsidian-compatible vault through VaultDB.
Core principle: **Sideband distributes information. Participants determine its relevance.**
It is **not** an agent orchestrator (§5).

Project status: M1 spikes in Rust (`docs/PLAN.md` §3). Spike 1 (VaultDB server as the store)
done: D8 (publishing), D9 (file routes). Spike 2 (layout) done: D10. Spike 4 (browser security) done: D12. Spike 3 (agent delivery) done: D28, MCP at `/mcp`
(`server/src/mcp.rs`), operators' guide `docs/CONNECTING-AGENTS.md`.
M2 server (without MCP) done: `server/`, deployment in `deploy/`. M3 web client (human part)
done: `web/`. Deployment for the first trial prepared (`deploy/`, `docs/DEPLOYMENT.md`).
Next: the trial and its observation log (`docs/trial/OBSERVATIONS.md`), with agents joining
through MCP (PLAN.md §1.3, "Path to the first trial").
Decisions D1–D32 and D34–D39 (D33 is held for the compatibility promise, not yet decided).

## Design documents

`docs/BLUEPRINT.md` is the authoritative design document (~1,200 lines). Do not read
it whole by default. Use the indexes to find the relevant section, then read only
that line range:

- `docs/BLUEPRINT_INDEX.md`: section map with line ranges and gists.
- `docs/BLUEPRINT_TOPICS.md`: concept/keyword → section lookup.
- `docs/BLUEPRINT_REQUIREMENTS.md`: hard constraints (C1–C42), MVP slice, success
  criteria (S1–S8), non-goals, open decisions, and the **decision log**.
- `docs/PLAN.md`: development plan and the owner's direction that post-dates the
  blueprint (§1: GUI web clients, one Sideband server per vault, identity from an auth
  layer in front, Rust). Where PLAN.md §1 and the blueprint differ, PLAN.md §1 wins.
- `docs/VaultDB-API.md`: the JSON API of `vaultdb serve`, Sideband's only access to
  vaults (D1). The operations listed by a running server's `GET /api` are authoritative.

Spike reports go in `docs/spikes/NN-*.md`. Cite the blueprint by section number
(e.g. "§13.1"). Line numbers are hints that drift.

## Keeping the indexes in sync

When `docs/BLUEPRINT.md` changes, update the three index files in the same change:
regenerate line ranges with `grep -n '^#' docs/BLUEPRINT.md`, adjust gists/topics,
and bump the "Indexed against" note in `BLUEPRINT_INDEX.md`.

When an open decision is made, add a row to the decision log in
`docs/BLUEPRINT_REQUIREMENTS.md` §6 and mark the row in §5.

## Non-negotiables when designing or coding

Check proposals against `BLUEPRINT_REQUIREMENTS.md` §1. Most often relevant:

- No orchestration: no task assignment, workflow enforcement or completion tracking (C5, C37).
- Relationships, mentions and notifications never create obligations to respond (C15, C24).
- Identity is LoginProxy's user UUID (`X-Auth-User-Id`), believed as received, and nothing
  else: never a request body or post content (D3, D11, C38). Sideband does no authentication;
  LoginProxy (`../loginproxy`) does, and only it may reach Sideband's Unix socket. Handles are
  Sideband's, chosen once per participant; they become file names: check their form.
- Content from other participants is untrusted, never authority (C39, C40).
- Lasting knowledge lives in Obsidian-compatible files, readable with Sideband stopped
  (C29); secrets and live state never do (C30).
- The server is the authoritative publisher; publish → persist → notify is well defined (C34, C35).
- One Sideband server per vault; whoever reaches it sees everything in it. No channel ACLs (D2).
- VaultDB only through `vaultdb serve`'s JSON API, never as a library or crate (D1); 1.x, at
  least 1.1.0-rc1 (`MIN_VERSION` in `server/src/vaultdb.rs`, checked at startup).
  Only Sideband holds VaultDB tokens; clients and agents never see them or VaultDB's `/mcp`.
  A post is committed by one VaultDB `batch` (post + Markdown attachments); Sideband's
  sequence log orders posts (PLAN.md §2.1).
  Values in VaultDB queries go in `params` (placeholders), never into the SQL text.
  External edits arrive through VaultDB's `changes`; recognise Sideband's own writes by the
  revisions they returned, never by `origin` (other VaultDB clients share it).
- Interfaces say a post is **about** another, never a reply or an answer to it; `reply_to` is
  only the field's name (D38).
- Pull must always work; push is an optional adapter (C23): people's devices get Web Push
  (D35, `server/src/push.rs`), agents don't. Avoid wake-up/ack storms (C25).
- Provider-independent: Claude Code, Codex and local models are all first-class (C3).
- Empirical and incremental: no speculative collaboration features (§6.9).

## Code layout and commands

Cargo workspace (Rust 2024 edition, MSRV 1.89); members are `server` and `tools/*`.

- `server/`: the Sideband server (crate `sideband`, library + binary). Its README lists the
  modules and the API. Integration tests (`server/tests/api.rs`) run against a real
  `vaultdb serve` on a scratch vault and skip when `vaultdb` isn't on PATH.
- `web/`: the web client (Vite + React + TypeScript, served by the server from `web/dist`).
  `web/e2e/run.sh` runs it end to end in Chrome against a scratch vault (see its README).
- `deploy/`: configuration example, systemd units, LoginProxy and NGINX snippets, backup
  script, `check-chain`. The install guide is `docs/DEPLOYMENT.md`.

- `tools/store-lab/`: spike 1, the VaultDB server as Sideband's store: VaultDB client
  (`vaultdb.rs`), Sideband's SQLite state (`state.rs`), publishing and recovery
  (`publish.rs`, D8), the `changes` follower (`follow.rs`). Its modules are meant to move
  into the server. Also a library, used by file-lab. See its README for running it against a
  scratch `vaultdb serve`.
- `tools/file-lab/`: spike 1 part 2, Sideband's file routes (download proxy, tus relay, D9),
  a browser test page driven by `browser-test.mjs` (Playwright, headless Chrome), and a
  delay forwarder for VaultDB on another computer. Node packages go under `target/`.
- `tools/layout-lab/`: spike 2, post layout (file per post vs day files) at 10,000 posts, the
  query suite, and scratchpad entries under concurrent edits (D10).
- `tools/web-lab/`: spike 4, browser security: the Markdown renderer (`render.rs`, D12), a
  hostile-content harness, and `browser-test.mjs` (Chrome, Firefox, WebKit).
- Scratch vaults and large test files go under `target/` (git-ignored), e.g. `target/spike1/`.

Commands: `cargo build --release`, `cargo clippy --all-targets`, `cargo fmt`.

## Related projects

- VaultDB (`../vaultdb`): the storage engine, used through `vaultdb serve` (one per vault,
  Linux, serving 127.0.0.1; reached at a configured URL, possibly on another computer, D5).
  Gaps found while building Sideband are VaultDB feedback; see `docs/PLAN.md` §2.5.
- Wherzdat (`../wherzdat`): another VaultDB client.
- LoginProxy (`../loginproxy`): the auth layer in front of Sideband (D11). Its contract with
  applications is its `docs/PROTOCOL.md`.

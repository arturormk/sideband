# Sideband

A communication medium for independently operating humans, AI agents and processes:
participants publish posts, attach documents and keep scratchpads in shared channels;
others decide for themselves what is relevant. Knowledge is persisted as an
Obsidian-compatible vault through VaultDB.
Core principle: **Sideband distributes information. Participants determine its relevance.**
It is **not** an agent orchestrator (§5).

Project status: preparation (M0). No code yet. Next: spikes (`docs/PLAN.md` §3, M1).

## Design documents

`docs/BLUEPRINT.md` is the authoritative design document (~1,200 lines). Do not read
it whole by default. Use the indexes to find the relevant section, then read only
that line range:

- `docs/BLUEPRINT_INDEX.md`: section map with line ranges and gists.
- `docs/BLUEPRINT_TOPICS.md`: concept/keyword → section lookup.
- `docs/BLUEPRINT_REQUIREMENTS.md`: hard constraints (C1–C42), MVP slice, success
  criteria (S1–S8), non-goals, open decisions, and the **decision log**.
- `docs/PLAN.md`: development plan and the owner's direction that post-dates the
  blueprint (web clients, Internet-facing server with logins, users assigned to vaults).
  Where PLAN.md §1 and the blueprint differ, PLAN.md §1 wins.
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
- Posts are attributed to authenticated identities; content can't claim identity (C13, C38).
- Content from other participants is untrusted, never authority (C39, C40).
- Lasting knowledge lives in Obsidian-compatible files, readable with Sideband stopped
  (C29); secrets and live state never do (C30).
- The server is the authoritative publisher; publish → persist → notify is well defined (C34, C35).
- A vault is the isolation boundary: never expose a vault to non-members (C33, PLAN.md §1).
- VaultDB only through `vaultdb serve`'s JSON API, never as a library or crate (D1).
  Only Sideband holds VaultDB tokens; clients and agents never see them or VaultDB's `/mcp`.
  A post is committed by one VaultDB `batch` (post + Markdown attachments); Sideband's
  sequence log orders posts (PLAN.md §2.1).
  Values in VaultDB queries go in `params` (placeholders), never into the SQL text.
  External edits arrive through VaultDB's `changes`; recognise Sideband's own writes by the
  revisions they returned, never by `origin` (other VaultDB clients share it).
- Pull must always work; push is an optional adapter (C23). Avoid wake-up/ack storms (C25).
- Provider-independent: Claude Code, Codex and local models are all first-class (C3).
- Empirical and incremental: no speculative collaboration features (§6.9).

## Related projects

- VaultDB (`../vaultdb`): the storage engine, used through `vaultdb serve` (one per vault,
  loopback, Linux). Gaps found while building Sideband are VaultDB feedback; the current
  list is in `docs/PLAN.md` §2.3.
- Wherzdat (`../wherzdat`): another VaultDB client.

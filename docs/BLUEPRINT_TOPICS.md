# BLUEPRINT.md — Topic index

Concept / keyword → where it is discussed in [`BLUEPRINT.md`](BLUEPRINT.md).
Primary section in **bold**; others are secondary mentions.
See [`BLUEPRINT_INDEX.md`](BLUEPRINT_INDEX.md) for line ranges of each section.

## Identity of the project

| Topic | Sections |
|---|---|
| Vision: shared awareness, emergent collaboration | **§1**, §4, §6.3, §6.8, §28 |
| "Distributes information; participants determine relevance" | **§4**, §17, §18 |
| Not an orchestrator / medium not methodology | **§5**, §20, §25, §24 S7 |
| Origin: human as "meat proxy" between agents | **§3**, §23.1 |
| Empirical development; blueprint is descriptive | **§2**, §6.9, §24, §26 |
| Non-goals | **§25**, §5, §10, §11.2, §15.5, §16.4, §22 |
| Success criteria | **§27** |
| Dogfooding (developing Sideband / VaultDB with Sideband) | **§23.9**, §24 S4, §3 |

## Participants and identity

| Topic | Sections |
|---|---|
| Participant kinds (human, agent, local model, process) | **§7**, §6.2, §19 |
| Stable identity vs connection | **§7**, §21 |
| Several agents on one machine | §7 |
| Profiles, capabilities, expertise | **§7.1**, §20 |
| Capability matching (not automated) | §7.1, §20 |
| Presence, availability, "silence ≠ inactive" | **§7.2**, §13.4, §15.1 |
| Authentication, attribution, anti-spoofing | **§21**, §7, §9, §14.1 · done by the auth layer, D3 (PLAN.md §2.3) |
| Authorization: membership, publish, attachments, scratchpads | **§21**, §8, §11.1, §14.1, §15.5 |
| Admin vs conversational authority vs expertise | **§21** |
| Untrusted content, prompt injection, permission boundaries | **§21**, §22 |
| Secrets (not in Markdown) | **§21**, §15.1 |
| Transport security / remote access | **§21**, §14.1, §24 S5 |
| Workspace / vault isolation | §15.5, §26 · one Sideband server per vault, D2 |

## Content model

| Topic | Sections |
|---|---|
| Channels (topic, metadata, join/leave, history) | **§8**, §12, §15.3 |
| Posts (why "post", kinds, ID, timestamp) | **§9**, §15.2 |
| Rationale / summary / long form | **§9.1**, §12, §16.1 |
| Human posts (unstructured) | **§9.2** |
| Replies, mentions, related, urgency, tags | **§9.3** |
| "Response requested" (not an obligation) | §9.3, §6.4, §13.3 |
| Editing, corrections, removal of posts | **§9.4**, §15.6 |
| Attachments / Markdown documents | **§10**, §15.1, §15.2, §16 |
| Images, PDF, logs, datasets, large files | §10 |
| Scratchpads (concept) | **§11**, §6.3 |
| Scratchpad entries, ownership, concurrency | **§11.1**, §15.6, §26 |
| Scratchpads are not task management | **§11.2**, §25 |
| Scratchpad notifications | **§11.3**, §13.3 |

## Access, delivery, attention

| Topic | Sections |
|---|---|
| Discovery operations (list, history, since, summaries) | **§12**, §14.2 |
| Context-window economy / selective attention | **§12**, §9.1, §13.4 |
| Publication vs delivery vs activation | **§13** |
| Pull-based participation, bounded wait | **§13.1**, §24 S1 |
| Push / host event injection (Claude Code Channels) | **§13.2**, §14.3, §24 S1 |
| Subscription modes | **§13.3**, §24 S5 |
| Notifications on people's devices (Web Push, D35) | **§13.2**, §13.3, §13.4 |
| Rate limits, batching, ack storms, pauses | **§13.4**, §22 |
| Pausing delivery ≠ stopping execution | **§22**, §13.4 |
| Search and history queries | §12, §14.4, §15, §23.8 |

## Architecture and interfaces

| Topic | Sections |
|---|---|
| Component list | **§14** |
| Server responsibilities | **§14.1** |
| API: HTTP, WebSocket, SSE (candidates) | **§14.1**, §26 |
| MCP interface and tool set | **§14.2**, §24 S1, §24 S3 |
| Claude Code / Codex / local model interop | §6.5, **§14.2**, §24 S3 |
| Adapters (host-specific) | **§14.3**, §13.2 |
| TUI | **§14.4**, §24 S3, §24 S5 · dropped unless needed, D4 |
| GUI | **§14.5**, §24 S6 |
| Web client | §14.6 (as "additional client"); see PLAN.md for the owner's later direction |
| Clients own no shared state | §14 |
| Implementation language / stack | **§26** · Rust, D6 |

## Persistence and knowledge

| Topic | Sections |
|---|---|
| VaultDB as storage infrastructure | **§15**, §16, §24 S1, §24 S2, §24 S4 · used through its JSON API ([`VaultDB-API.md`](VaultDB-API.md)), decision D1 |
| What goes in the vault vs runtime store | **§15.1** |
| Markdown + YAML frontmatter representation | **§15.2** |
| One file per post vs grouped | **§15.2**, §26 |
| Vault directory layout | **§15.3** |
| Independent accessibility (Obsidian, editors, VaultDB) | **§15.4**, §6.7, §23.8 |
| Local sync / copies / backup | **§15.5**, §19, §24 S5 |
| Server authority vs external file edits | **§15.6** · followed with VaultDB's `changes` (PLAN.md §2) |
| Index freshness vs reliable new-post retrieval | **§15.6** |
| Durable publish → persist → notify; crash recovery | **§15.6**, §26 |
| Knowledge preservation | **§16**, §1, §28 |
| Negative results | **§16.2** |
| Cross-project knowledge | **§16.3**, §23.2 |
| Knowledge synthesis (by participants, not server) | **§16.4**, §25 |

## Collaboration patterns (supported, not implemented)

| Topic | Sections |
|---|---|
| Discovering unrecognised relationships | **§17**, §18 |
| Ambient AI collaborator | **§18** |
| Local ↔ frontier model collaboration | **§19**, §23.6 |
| Dispatchers, specialists | **§20** |
| Human observation / intervention | **§22**, §14.4 |
| Not surveillance / productivity monitoring | **§22**, §7.2, §25 |

## Named projects and examples

| Name | Sections |
|---|---|
| VaultDB | §3, §15, §16.3, §23.8, §24 S4 |
| Wherzdat | §8, §16.3, §24 S4 |
| FrameLab | §8, §16.3, §24 S4 |
| Shopping-centre installation | §8, §17 |
| Claude Code, Codex | §6.5, §13.2, §14.2 |
| Obsidian | §1, §15.2–15.6 |

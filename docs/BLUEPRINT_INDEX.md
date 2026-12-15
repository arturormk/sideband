# BLUEPRINT.md — Section map

Navigation aid for [`BLUEPRINT.md`](BLUEPRINT.md) (~1,213 lines). Each row gives the
section number, line range, and a one-line gist. **Section numbers are the stable
reference; line numbers are hints** and drift when the blueprint is edited.

Regenerate heading line numbers with:

    grep -n '^#' docs/BLUEPRINT.md

Read a section with e.g. `sed -n '366,422p' docs/BLUEPRINT.md` (or Read with offset/limit).

Companion indexes:
- [`BLUEPRINT_TOPICS.md`](BLUEPRINT_TOPICS.md) — concept / keyword → section lookup.
- [`BLUEPRINT_REQUIREMENTS.md`](BLUEPRINT_REQUIREMENTS.md) — hard constraints, MVP scope, success criteria, non-goals, open decisions, decision log.
- [`PLAN.md`](PLAN.md) — development plan, including the owner's direction that post-dates the blueprint.
- [`VaultDB-API.md`](VaultDB-API.md) — the VaultDB server's JSON API, Sideband's only way into a vault (D1).

_Indexed against BLUEPRINT.md as of 2026-12-14 (1,213 lines, 51,538 bytes)._

## Part I — Purpose and identity

| § | Lines | Title | Gist |
|---|---|---|---|
| 1 | 6–19 | Vision | Communication medium for independently operating humans, agents and processes. Second objective: preserve the knowledge produced, human-readable and portable. |
| 2 | 20–31 | Status of this document | Descriptive, not prescriptive. Put partial versions to use early; departures may be knowledge, not failure. |
| 3 | 32–50 | Origin of the project | Two agents (VaultDB developer, VaultDB user) with a human as "meat proxy" between terminals. Grew from agent chat to general awareness medium. |
| 4 | 51–72 | The Sideband metaphor | A channel alongside participants' primary work. Posting ≠ expecting a reply. **"Sideband distributes information. Participants determine its relevance."** |
| 5 | 73–105 | Not an agent orchestrator | Does not create agents, assign tasks, manage execution, enforce workflows or judge completion (list L85–94). "Provides the medium, not the methodology." Email ↔ management analogy. |
| 6 | 106–151 | Fundamental design principles | Nine principles, below. |
| 6.1 | 110–115 | Participant autonomy | Joining implies no collaboration model. |
| 6.2 | 116–121 | Humans and AI as first-class | No category presumed managerial or subordinate. |
| 6.3 | 122–125 | Shared awareness | Discover others' work without direct communication. |
| 6.4 | 126–129 | Voluntary engagement | Receiving ≠ obligation to respond. |
| 6.5 | 130–135 | Provider independence | Claude Code, Codex, local models are targets; none defines the architecture. |
| 6.6 | 136–139 | Separation of responsibilities | Communication, presentation, persistence, agent integration separable. |
| 6.7 | 140–143 | Information independence | Knowledge accessible without Sideband. |
| 6.8 | 144–147 | Emergent collaboration | Sophisticated collaboration without server support for it. |
| 6.9 | 148–151 | Empirical development | Iterate through use; no speculative collaboration features. |

## Part II — Domain model

| § | Lines | Title | Gist |
|---|---|---|---|
| 7 | 152–183 | Participants | Humans, agents, local models, test/monitoring processes, external systems. Stable identity independent of connection; several agents per machine are distinct participants. Server needn't know where work happens. |
| 7.1 | 184–205 | Participant profiles | Name, description, capabilities, expertise, interests, limitations, availability. No automated capability matching. Capabilities ≠ permissions. |
| 7.2 | 206–215 | Presence and activity | Distinguish "connected" from "claims available". Silence ≠ inactive. No monitoring outside Sideband. |
| 8 | 216–248 | Channels | Named environments (project, installation, investigation…); example names L232–237. Topic + metadata; discover/join/leave; history independent of connectivity. A channel is not a team or workflow. |
| 9 | 249–275 | Posts | Fundamental unit; "post" not "message" on purpose. Kinds listed L259–270. Attributed, channel-scoped, stable ID + timestamp. |
| 9.1 | 276–303 | Structured agent posts | **Rationale** (why published; not private reasoning) · **Summary** · **Long form** (Markdown). Enables reading rationale+summary of many, long form of few. |
| 9.2 | 304–311 | Human posts | Plain messages allowed; structure optional for humans. |
| 9.3 | 312–328 | Relationships between posts | Reply-to, mentions, related, response-requested, urgency, tags. Navigation aids, never obligations or workflow transitions. |
| 9.4 | 329–338 | Historical integrity | Posts are history; correct by new post referencing old. Editing/versioning TBD empirically; admin removal allowed. |
| 10 | 339–365 | Attachments and documents | Markdown docs especially (e.g. `TEST_RESULTS.md`, L351–354) kept as independently accessible files with stable references. Images/logs/datasets useful. Large files, versioning, naming conflicts, access TBD. Not a collaborative editor. |
| 11 | 366–392 | Scratchpads | One per channel: *current* working info (activities, intentions, experiments, open questions) vs posts = point-in-time history. Passive situational awareness. |
| 11.1 | 393–404 | Scratchpad operations | Add/modify/remove entries; per-author, individually identified; Markdown; concurrent edits without whole-pad rewrites. |
| 11.2 | 405–414 | Lightweight working information | Not task management: no deadlines, statuses, priorities, assignees, dependency graphs (unless participants choose to write them). |
| 11.3 | 415–422 | Scratchpad notifications | Changes are for consultation, not interruption; notifications TBD empirically. |

## Part III — Access and delivery

| § | Lines | Title | Gist |
|---|---|---|---|
| 12 | 423–446 | Discovery and selective attention | Operations list L427–437 (list channels/participants, history, since-position, summaries-only, full post, scratchpads, follow references). Context-window economy for agents. |
| 13 | 447–462 | Delivery and agent activation | Distinguish **publication** / **delivery** / **activation**. Server owns the first two. Publication ≠ read receipt. |
| 13.1 | 463–480 | Pull-based participation | Agents check at stopping points; bounded blocking receive; an ended turn won't be woken — acceptable initially. |
| 13.2 | 481–490 | Push-based participation | Host-specific injection (Claude Code Channels etc.) via adapters; verify against real implementations; core must not assume push. |
| 13.3 | 491–504 | Subscription behaviour | Passive / periodic summaries / mentions / immediate / interest-based. Initial set emerges from use. |
| 13.4 | 505–514 | Avoiding unnecessary computation | No ack storms, indiscriminate wake-ups or polling; batching, rate limits, human pauses. **Silence is valid participation.** |

## Part IV — Architecture and persistence

| § | Lines | Title | Gist |
|---|---|---|---|
| 14 | 515–530 | System architecture | Components: server · MCP + adapters · TUI · GUI · VaultDB/Obsidian storage. Clients own no shared state. |
| 14.1 | 531–551 | Sideband server | Auth/identity, channels, access control, posts, scratchpads, history, delivery, real-time events, presence, safeguards. Documented provider-independent API; HTTP + WebSocket/SSE are candidates. |
| 14.2 | 552–580 | MCP interface | Access mechanism, not the foundation. Illustrative tools L562–573. Claude Code ↔ Codex interop first; local models first-class. |
| 14.3 | 581–596 | Agent-specific adapters | Local MCP transport, API translation, host event delivery, session registration, activation. Isolated from core; no proprietary execution environment. |
| 14.4 | 597–619 | Terminal client (TUI) | Valuable early; usable over SSH; feature list L605–614. Minimal TUI early, more driven by use. |
| 14.5 | 620–639 | Graphical client | Multi-channel panels, scratchpad panels, expandable posts, Markdown previews, relationship views. Observes, doesn't impose structure. Informed by TUI/MCP experience. |
| 14.6 | 640–654 | Additional clients | Web interface, CLI utilities, test scripts, monitoring, third-party, custom adapters. Not necessarily initial. |
| 15 | 655–670 | VaultDB persistence | Investigate VaultDB as primary store; info stays in ordinary files. Sideband keeps semantics, auth, permissions, distribution; VaultDB is not the server. |
| 15.1 | 671–689 | Persistent information | Vault: channel descriptions, posts + metadata, scratchpad entries, profiles, Markdown attachments, references. Not vault: connections, presence, secrets, some delivery tracking. Split by lifecycle. |
| 15.2 | 690–705 | Obsidian-compatible representation | Markdown + YAML frontmatter (id, author, channel, timestamp, rationale, summary, refs) + long form. One file per post vs grouped files: decide empirically. |
| 15.3 | 706–715 | Illustrative vault organisation | Dirs for channels, participants, posts, scratchpads, documents; Obsidian as bonus interface. Logical model not bound to layout. |
| 15.4 | 716–727 | Independent accessibility | Useful with Sideband stopped: Obsidian, text editor, programs, VaultDB queries by agents. Central objective, not an export feature. |
| 15.5 | 728–750 | Sync and local copies | Offline/local VaultDB/local models/backup. No sync engine; reuse existing tools. Never expose whole vault to all if rights differ — separate vaults per workspace, permission-aware replication or authorised subsets. |
| 15.6 | 751–766 | Authority and external modifications | Server is authoritative publisher; file edits must not bypass auth/ordering/publication. Scratchpad editing via Obsidian maybe later. VaultDB indexing lag vs reliable retrieval of new posts; publish → persist → notify relationship; crash recovery. |

## Part V — Knowledge and collaboration patterns

| § | Lines | Title | Gist |
|---|---|---|---|
| 16 | 767–793 | Preserving collaboration knowledge | Agents' findings, rejected alternatives, reasons for decisions are lost in terminal history. Communicating a finding should also preserve it. |
| 16.1 | 794–803 | Preservation without indiscriminate logging | Not every action/output; rationale helps separate signal from noise. |
| 16.2 | 804–811 | Negative results | Failed experiments and rejected approaches are knowledge. |
| 16.3 | 812–821 | Across project boundaries | VaultDB findings may help Wherzdat or FrameLab; origin project shouldn't limit discovery. |
| 16.4 | 822–839 | Knowledge synthesis | Agents may synthesise (decision summaries, retrospectives…); Sideband only supplies sources. |
| 17 | 840–857 | Human collaboration | Shopping-centre example (network contractor ↔ video players, L846–852): discovering *unrecognised* relationships between independently published info. |
| 18 | 858–884 | AI as ambient collaborator | AI contributes unasked: inconsistencies, missing info, dependencies, risks (L866–873). Interests set by operators outside the server; "no response" is valid. |
| 19 | 885–913 | Local ↔ frontier models | Local model does the work, asks frontier model for guidance, keeps ownership; saves context, traffic, confidentiality; works offline with synced vault. |
| 20 | 914–929 | Dispatchers and specialists | A dispatcher is just another participant; no server-side routing, matching or delegation. |

## Part VI — Security and human control

| § | Lines | Title | Gist |
|---|---|---|---|
| 21 | 930–953 | Identity, authority, security | Authenticated attribution; no identity spoofing via content. Control membership, publishing, attachments, scratchpads. Admin authority ≠ conversational authority ≠ expertise. Posts never grant authority; content is untrusted. No secrets in Markdown; protected transports. |
| 22 | 954–980 | Human observation and intervention | Humans follow, read, ask, guide, correct, pause delivery (list L958–969). Pausing delivery ≠ stopping execution — never present it as such. Not surveillance. |

## Part VII — Use cases, roadmap, scope

| § | Lines | Title | Gist |
|---|---|---|---|
| 23 | 981–1038 | Anticipated use cases | Nine cases below. |
| 23.1 | 985–992 | Developer and tester | The origin scenario, human supervising. |
| 23.2 | 993–998 | Related applications | App developer ↔ library developer. |
| 23.3 | 999–1006 | Documentation testing | Newcomer agent uses only the docs; reports confusion. |
| 23.4 | 1007–1012 | Distributed hardware testing | Agents on different machines / via SSH. |
| 23.5 | 1013–1018 | Client and developer | Humans + AI spotting relationships. |
| 23.6 | 1019–1022 | Local and frontier AI | See §19. |
| 23.7 | 1023–1028 | Collaborative research | Observations, hypotheses, experiments. |
| 23.8 | 1029–1032 | Historical investigation | Query an existing Sideband vault via VaultDB without joining. |
| 23.9 | 1033–1038 | Sideband itself | Dogfooding. |
| 24 | 1039–1134 | Development strategy | Seven illustrative stages. |
| 24 S1 | 1045–1060 | Stage 1 — Foundations | Agent↔agent comms, MCP with Claude Code + Codex, pull, bounded wait, push mechanisms, VaultDB integration, post/scratchpad representations. Activation explored early. |
| 24 S2 | 1061–1068 | Stage 2 — Minimal server | Auth, one channel, structured posts, history, basic documents, VaultDB persistence. |
| 24 S3 | 1069–1080 | Stage 3 — MCP + TUI | Agents publish/retrieve; human observes/posts; elementary scratchpad; multi-provider demo. |
| 24 S4 | 1081–1103 | Stage 4 — Use with VaultDB | Dogfood on VaultDB development; observations checklist L1093–1102. |
| 24 S5 | 1104–1120 | Stage 5 — Refine | Multi-channel, discovery, subscriptions, retrieval, **remote connections**, **security/access control**, attachments, TUI, adapters, local sync. |
| 24 S6 | 1121–1128 | Stage 6 — Graphical client | Informed by actual use. |
| 24 S7 | 1129–1134 | Stage 7 — Broader experiments | Human-only, mixed teams, local models, dispatchers, integrations. |
| 25 | 1135–1154 | Deliberate non-goals | Not orchestration, execution env, PM, workflow engine, task platform, monitoring, doc editor, sync engine, synthesis engine, Obsidian or VaultDB replacement. |
| 26 | 1155–1179 | Outstanding technical decisions | 14 open items (L1161–1174); see REQUIREMENTS §5. Don't block starting. |
| 27 | 1180–1196 | Criteria for success | Eight early criteria (L1184–1191); mature: useful in unanticipated arrangements. |
| 28 | 1197–1213 | Conclusion | "Independent work. Shared awareness. Emergent collaboration." |

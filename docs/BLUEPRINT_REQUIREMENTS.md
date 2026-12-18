# BLUEPRINT.md — Requirements digest

Condensed, checkable extract of [`BLUEPRINT.md`](BLUEPRINT.md): hard constraints,
MVP scope, success criteria, non-goals and open decisions. Paraphrased — consult
the cited section (and line hint) for exact wording. The blueprint itself is
descriptive, not a fixed spec (§2).

Direction given by the owner after the blueprint was written (web clients,
Internet-facing server, users assigned to vaults) is recorded in
[`PLAN.md`](PLAN.md) §1 and, once acted on, in the decision log (§6 below).

## 1. Hard constraints ("must" / "must not" / "should not")

Things a design or implementation should never violate.

| # | Constraint | § | Line |
|---|---|---|---|
| C1 | Joining Sideband must not imply a particular collaboration model. | 6.1 | 114 |
| C2 | No participant category (human/AI/process) is presumed managerial or subordinate. | 6.2 | 120 |
| C3 | No dependency on a particular AI provider, model, agent implementation or programming environment. | 6.5 | 132–134 |
| C4 | Communication, presentation, persistence and agent-specific integration stay separable. | 6.6, 14.3 | 138, 593 |
| C5 | Not an orchestrator: no creating/terminating agents, assigning tasks, managing execution, enforcing workflows, judging completion, mandatory reporting. | 5, 20 | 83–94, 926 |
| C6 | Participant identity is stable and independent of any network connection. | 7 | 167–169 |
| C7 | Several agents on one machine can be distinct participants. | 7 | 171 |
| C8 | No automated capability matching (initially); advertised capabilities are never permissions. | 7.1 | 202–204 |
| C9 | Distinguish "connected" from "claims available"; never assume a silent participant is inactive. | 7.2 | 210–212 |
| C10 | No monitoring of activity outside Sideband without an explicit, justified feature. Not a surveillance/productivity system. | 7.2, 22 | 214, 977–979 |
| C11 | Channel history persists independently of participants' connectivity. | 8 | 245 |
| C12 | Creating a channel establishes no team, hierarchy or workflow. | 8 | 247 |
| C13 | Posts are attributed to an authenticated participant and have a stable ID and timestamp. | 9, 21 | 272–274, 932 |
| C14 | Humans may post plain messages; rationale/summary never required of them. | 9.2 | 306–308 |
| C15 | Post relationships (reply, mention, response requested, urgency) never create obligations or workflow transitions. | 9.3 | 327 |
| C16 | Published posts are historical; corrections are new posts (editing TBD). Admin removal allowed. | 9.4 | 331–337 |
| C17 | Markdown attachments are preserved as independently accessible files with stable references. | 10 | 347, 358 |
| C18 | Sideband is not a collaborative document editor. | 10 | 364 |
| C19 | Scratchpad entries are per-author, individually addressable; concurrent edits don't require rewriting the whole pad. | 11.1 | 397–403 |
| C20 | Scratchpads impose no deadlines, statuses, priorities, assignees or dependencies. | 11.2 | 411 |
| C21 | Agents can read rationale/summary without long form; retrieve posts since a position. | 12, 9.1 | 433–434 |
| C22 | Publication must not be treated as confirmation of reading or processing. | 13 | 461 |
| C23 | The core server must not assume push-based activation; pull must always work. | 13.2 | 489 |
| C24 | A notification never inherently requires a response. | 13.3 | 503 |
| C25 | Don't encourage ack storms, indiscriminate wake-ups or needless polling. | 13.4 | 507 |
| C26 | Clients (GUI, TUI, MCP, web) own no shared state other participants need. | 14 | 529 |
| C27 | MCP is an access mechanism, not the core architecture; agents need no knowledge of internal representation. | 14.2 | 556–558 |
| C28 | No proprietary Sideband execution environment for agents. | 14.3 | 595 |
| C29 | Enduring knowledge lives in ordinary Obsidian-compatible files, useful with Sideband stopped. Central objective, not an export. | 15, 15.4 | 661, 718–726 |
| C30 | Secrets, live connections and transient presence are not stored in shared Markdown. | 15.1, 21 | 686, 950 |
| C31 | Logical data model is not bound to an initial directory layout. | 15.3 | 714 |
| C32 | No general-purpose vault sync engine. | 15.5, 25 | 741, 1146 |
| C33 | Never expose a whole vault to participants whose access rights differ. | 15.5 | 747 |
| C34 | The server is the authoritative publisher; direct file edits must not bypass auth, access control, ordering or publication semantics. | 15.6 | 753–755 |
| C35 | Publish, durable persist and notify have well-defined relationships; interrupted operations are recoverable. | 15.6 | 761–765 |
| C36 | Don't log every action or output; preserve purposeful contributions. | 16.1 | 796 |
| C37 | Roles (advisor, dispatcher, critic…) are set outside the server; server doesn't implement or enforce them. | 18, 20 | 879–881, 926 |
| C38 | A participant must not be able to claim another's identity through content. | 21 | 934 |
| C39 | Receiving a post never grants authority; Sideband must not circumvent an agent environment's permission boundaries. | 21 | 942–944 |
| C40 | Incoming content (incl. attached Markdown) is untrusted; agents distinguish requests from authoritative instructions. | 21 | 946 |
| C41 | Sensitive information protected in transit, storage, replication and sync; authenticated, protected transports. | 21 | 948–952 |
| C42 | Communication controls (pause delivery) must not be presented as execution controls. | 22 | 973–975 |

## 2. Minimum usable implementation (§24 Stages 2–3, L1061–1080)

The blueprint's first usable slice:

1. Authenticated participants (authenticated by the auth layer in front of Sideband, D3: LoginProxy, D11).
2. A shared channel (one is enough at first).
3. Structured posts (rationale / summary / long form) and plain human posts.
4. History retrieval, including "since position" and summaries-only.
5. Basic publication of documents (attachments).
6. Persistence through VaultDB in Obsidian-compatible form.
7. Minimal MCP integration: agents publish and retrieve.
8. A human interface to observe and post (blueprint: TUI; owner: a GUI web client, D4).
9. Elementary scratchpad.
10. Demonstrated collaboration between independently launched agent sessions, ideally from more than one provider.

Explicitly not required in the first version: every channel, subscription or permission feature (L1067).

## 3. Success criteria (§27, L1184–1191)

| # | Criterion |
|---|---|
| S1 | Independently launched agents communicate without a human relaying. |
| S2 | Humans observe and participate. |
| S3 | Participants decide relevance independently. |
| S4 | Agents retrieve information without consuming whole histories. |
| S5 | Scratchpads give useful awareness of ongoing work. |
| S6 | Findings and Markdown documents are preserved in an independently accessible vault. |
| S7 | VaultDB can query the accumulated information. |
| S8 | Architecture independent of AI providers and collaboration strategies. |

Mature success: useful in arrangements nobody anticipated (L1193–1195).

## 4. Non-goals (§25, L1137–1149)

Not: an agent orchestration framework · an AI model execution environment ·
a project management system · a workflow automation engine · a task assignment
platform · an employee monitoring system · a general-purpose document editor ·
a general-purpose vault sync engine · a knowledge synthesis engine ·
a replacement for Obsidian · a replacement for VaultDB.

## 5. Open decisions (§26, L1161–1174, plus scattered "TBD empirically")

Rows marked **→ Dn** are settled; see the decision log (§6).

| Decision | Also discussed |
|---|---|
| Implementation language | §26 · **→ D6: Rust** |
| How Sideband uses VaultDB (library, crate, server) | §15 · **→ D1: `vaultdb serve` JSON API** |
| Internal server architecture | §14.1 |
| Transport protocol (HTTP + WebSocket/SSE?) | §14.1 |
| Deployment model for MCP interface / adapters (in-server HTTP MCP vs local stdio adapter) | §14.2, §14.3 |
| Where VaultDB runs relative to Sideband | §15 · **→ D5: same computer or another; network configuration makes it reachable** |
| Post representation and granularity (file per post vs grouped) | §15.2 · **→ D10: file per post** (spike 2) |
| Scratchpad concurrency and mutation semantics | §11.1, §15.6 · **→ D10: entries by heading, re-apply or entry conflict** (spike 2) |
| Attachment storage, versioning, naming conflicts, large files | §10 · size limit **→ D7: 4 GiB, hard**; serving and uploading **→ D9: file routes**; safe serving **→ D12**; partly D1 (VaultDB uploads up to 4 GiB with `PUT /files`/tus, downloads with ranges and thumbnails via `GET /files`; attachments under `Documents/<post id>/`, PLAN.md §2–2.1) |
| Durable publication and notification guarantees | §15.6 · **→ D8: publishing protocol** (spike 1) |
| Participant vs connection identity semantics | §7 · partly D3, **→ D11** (a participant is a LoginProxy user UUID with a Sideband handle; `X-Auth-Session-Id` per connection) |
| Authentication and authorisation mechanisms (humans vs agents) | §21 · **→ D3: an auth layer in front of Sideband; D11: LoginProxy** (sessions for people, access tokens for agents; membership is a LoginProxy realm) |
| Channel and workspace isolation | §15.5 · **→ D2: one Sideband server per vault; no channel ACLs** |
| Agent activation and delivery mechanisms | §13 |
| Local vault sync policies | §15.5 |
| Client technology (TUI, GUI, web) | §14.4–14.6 · **→ D4: GUI web client; TUI only if needed** |
| Post editing / versioning / deletion | §9.4 |
| How channels come to exist and change | §8 · **→ D13: participants create them; archived, never deleted; renamed only offline by an administrator (D16)** |
| Moving posts between channels | §8, §9.4 · **→ D14: any participant; replies in the channel go along; the old place keeps a note** |
| Subscription modes offered first | §13.3 |
| Scratchpad change notifications | §11.3 |
| Where non-vault state lives (sessions, presence, cursors, credentials) | §15.1 · partly D3 (credentials and sessions in the auth layer; Sideband's SQLite holds operational state) |

## 6. Decision log

Record decisions here as they are made (date · decision · blueprint § · rationale/link).

| Date | Decision | § | Notes |
|---|---|---|---|
| 2026-12-14 | **D1.** Sideband uses VaultDB only through its server: one `vaultdb serve` per vault, called over the JSON API ([`VaultDB-API.md`](VaultDB-API.md)) with the vault's token, at a URL the network configuration provides (D5). No library or crate dependency. Only Sideband holds VaultDB tokens; browsers and agents reach vault content through Sideband's own API and MCP, and attachment bytes through Sideband proxying VaultDB's `GET /files`, `PUT /files` and tus `/uploads`, with Sideband choosing every path. VaultDB signed links are not given to browsers. Values in Sideband's queries go only through VaultDB's `params` placeholders (its D26), never into SQL text. External vault edits are followed with VaultDB's `changes` (its D31); Sideband recognises its own writes by the revisions they returned, not by `origin`. Publishing follows PLAN.md §2.1: attachments first, into the draft's `Documents/<id>/`; the post and its Markdown attachments are written in one VaultDB `batch`, the commit point, and Sideband's own sequence log orders posts. | §15, §15.6; C33, C34, C35 | Owner decision. Keeps one engine, index and write path per vault, as VaultDB requires, and decouples Sideband's language and release cycle from VaultDB's. Costs: a process per vault, an HTTP hop per write, and the gaps in PLAN.md §2.5 (changes are followed by polling `changes` with `wait`, not pushed; VaultDB 1.x changes only by additions, its D30). |
| 2026-12-15 | **D2.** One Sideband server per vault. A server knows exactly one vault and one VaultDB. A login that reaches several vaults is handled above Sideband (D3), and each vault stays independent. There is no membership finer than the vault: every participant who reaches a server sees all of its channels, posts, scratchpads and profiles. | §8, §15.5, §17; C33 | Owner decision. Sideband exists so participants can catch information whose relevance its author didn't see (§4, §17); channel ACLs would defeat that. Removes multi-vault routing and supervision from Sideband (PLAN.md §1.2). |
| 2026-12-15 | **D3.** Sideband does no authentication and believes the identity it receives: the `X-Sideband-User` header, as presented, set by an auth layer in front. It never takes identity from request content; a request without the header is refused; usernames are checked only for being safe as file names. A new username becomes a participant with an empty profile. Keeping Sideband reachable only through the auth layer (loopback or a private address) is the deployment's job. The auth layer is a separate project, addressed later (an idea: a standard auth proxy that rewrites HTTP requests as a script directs). **Revised by D11:** the auth layer is LoginProxy; identity is its user UUID, the handle is Sideband's. | §7, §21; C13, C30, C38, C41 | Owner decision. Keeps credentials out of Sideband, lets one login serve several vaults, and leaves Sideband independent of any particular auth layer. Agent requirements for it are listed in PLAN.md §2.3. |
| 2026-12-15 | **D4.** Human participants use GUI clients, first a web client. The TUI is dropped from the plan, to be built only if a need appears. | §14.4–14.6 | Owner decision: posts carry images, PDFs and video, which a terminal shows poorly. |
| 2026-12-15 | **D5.** VaultDB and the vault may run on Sideband's computer or on another Linux computer. Network configuration makes VaultDB reachable, although VaultDB itself serves only 127.0.0.1; Sideband is configured with VaultDB's URL and a token source (the vault's token file locally, otherwise a file or command the deployment provides), re-read after a 401. The configuration must deliver requests with a loopback `Host`, as VaultDB requires, and protect traffic between computers. | §15, §21; C41 | Owner decision (PLAN.md §2.4). |
| 2026-12-15 | **D6.** The Sideband server is written in Rust (tokio, axum, `rmcp`, SQLite). It still uses no VaultDB crates (D1). | §26 | Owner decision. Same toolchain and MCP library as VaultDB. Crate choices are recorded in `CHOOSING-TECH-STACK.md` after M1. |
| 2026-12-15 | **D7.** Attachments may be up to **4 GiB** each (revised the same day from 16 GB), VaultDB's hard upload limit, with no per-participant or per-vault quotas. Normal attachments are expected below 100 MB; large files such as raw video are allowed rather than pushed to other channels. Sideband refuses a larger upload before forwarding it (from `Content-Length` or tus `Upload-Length`). A 413 from VaultDB is final: never retried, reported as "file too large". Large uploads use tus so they resume after interruption. | §10 | Owner decision: if a team has no better way to share a large file, let them. Revised after VaultDB's reply to spike 1: its 4 GiB limit (`MAX_UPLOAD`) will not be raised or made configurable. |
| 2026-12-15 | **D8.** Publishing protocol, from spike 1. (1) A per-channel lock is held from allocating a post's seq to marking it published, so seqs commit in order; it costs no throughput, since VaultDB serializes writes. (2) Under that lock, before allocating, any pending seq of the channel is settled from the disk (post there with the right id → published; absent → released and reused), so seqs are gapless; if VaultDB can't be reached, nothing is allocated. (3) A request that never reached VaultDB, or a VaultDB error, wrote nothing: release the seq; a request sent without a readable answer is unknown: leave it pending. (4) Startup reconciles all pending seqs and in-flight writes before serving. (5) Own writes are recorded as in flight before writing and matched by (path, revision) afterwards; changes to in-flight paths are held. (6) One Sideband process per vault, with an exclusive lock on its state. | §15.6; C16, C34, C35 | [Spike 1](spikes/01-vaultdb-server-store.md): 1,200+ posts, concurrent posters, Sideband and VaultDB killed mid-publish; the log always matched the vault. Supersedes PLAN.md's earlier "void seqs leave gaps". |
| 2026-12-15 | **D9.** File routes, from spike 1 part 2. (1) Browsers get file bytes only through Sideband, never from VaultDB or with VaultDB's signed links (D3, D5); Sideband streams them, passes `Range`, `If-Range`, `If-None-Match`, `rev` and `size` up, and returns only a listed set of headers, VaultDB's sandboxing headers included. (2) Attachments are linked with `rev=` (immutable caching). (3) `size=` only for PNG, JPEG, GIF and WebP. (4) Uploads go to Sideband's own tus `/uploads`: the client names channel, draft and file; Sideband builds the path, refuses more than 4 GiB before forwarding, keeps VaultDB's upload id with its owner in its state, and relays pieces without a short timeout. (5) VaultDB may be on another computer: one round trip per publish and per file request. | §10, §15; C33, C41; D3, D5, D7 | [Spike 1](spikes/01-vaultdb-server-store.md) part 2: seeking in MP4 and WebM in Chrome, caching, thumbnails, 4 GiB from Chrome through a Sideband restart and a closed tab (byte-identical), delays up to 60 ms. |
| 2026-12-16 | **D10.** Post and scratchpad layout, from spike 2. (1) One file per post, `Channels/<ch>/Posts/<YYYY-MM>/<stamp>-<seq>-<author>.md`, metadata in frontmatter, body byte for byte; never grouped. (2) Scratchpads: one file per author per channel; an entry is a `##` section identified by its heading text. (3) Sideband edits an entry with `replace_section` at the last revision it saw; on a 409 it re-reads and applies the edit again if its entry is unchanged, else reports an entry conflict to the author and never overwrites. (4) Duplicate headings and VaultDB conflict copies are reported to the author. | §8, §9, §11, §15.2; C16, C19, C29 | [Spike 2](spikes/02-post-layout.md), 10,000 posts in each layout: per-post answered every query exactly in 4–15 ms. Day files broke per-post search, altered 968 bodies, and wrote 57× the bytes. Scratchpad: no silent loss in four runs of ~300 edits against ~1,200 concurrent editor saves each. |
| 2026-12-17 | **D11.** The auth layer is LoginProxy; this revises D3. (1) **Identity is LoginProxy's user UUID**, `X-Auth-User-Id`, believed as received and from nothing else (C38). LoginProxy never discloses usernames (its blueprint §10), so there is no `X-Sideband-User`. A request without an identity is refused. (2) **Handles are Sideband's.** A UUID seen for the first time is a participant to onboard (LoginProxy's onboarding rule: idempotent, keyed by the UUID). The participant chooses a handle once: unique in the server, checked for a safe file-name form (as D3 checked usernames). The handle names files (profile, scratchpad, post file names, D10) and is used for mentions. The profile file `Participants/<handle>.md` records the UUID in its frontmatter, so the mapping is readable with Sideband stopped (C29). Until a handle is chosen, the participant can read but not write. Renaming a handle is left open (it renames files). (3) **Kind** comes from `X-Auth-User-Kind`: `person` is a person, `service` (a LoginProxy service account) is an agent; descriptive only (C2). Agents get service accounts and access tokens limited to their vault's application (`--app`). `X-Auth-Session-Id` tells a participant's connections apart (§7). (4) **Only LoginProxy can reach Sideband:** Sideband listens on a Unix socket on LoginProxy's computer, reachable only by LoginProxy, not loopback TCP, where any local user could send the headers. (5) **Who reaches a vault is a LoginProxy realm; each vault's Sideband has its own session scope** (owner decision; this is how D2's "handled above Sideband" is met). A scope alone separates logins, not members: every account of a realm can sign in to each of its scopes. Vaults with the same members may share a realm; a vault with different members gets its own realm (C33), whose accounts have their own UUIDs. One login reaching several vaults is therefore not offered. (6) **CSRF:** LoginProxy refuses cross-origin requests with unsafe methods that a session cookie authenticates (its ADR 0014); Sideband keeps state changes off `GET`. Spike 4 no longer needs to design CSRF protection. (7) Agents authenticate for MCP with a LoginProxy access token in `Authorization` (Claude Code `--header`, Codex `--bearer-token-env-var`); MCP's OAuth flow is not offered. Sideband never sees the token. (8) Sideband's web client renders the login page (LoginProxy performs the login and forwards the result); it must be on Sideband's host, since LoginProxy's cookies are host-only. (9) Sideband reaches VaultDB as before, with VaultDB's token on VaultDB's own listener (D1, D5). VaultDB is never behind LoginProxy: it has no web interface and no user accounts, and serves only trusted local services such as Sideband. | §7, §21; C2, C13, C29, C33, C38, C41 | Owner decisions on identity and membership (2026-12-17), during LoginProxy Milestone 7. LoginProxy's side was verified with its reference application behind it (LoginProxy `examples/deployment/check.sh`): sign-in redirect, a refused cross-site write, forged identity headers ignored, service-account access tokens, SSE, 40 MiB uploads and downloads, and range requests through LoginProxy. Sideband code follows in M2. |
| 2026-12-17 | **D12.** Browser security baseline, from spike 4. (1) **Markdown is rendered on the server** in one module: pulldown-cmark (CommonMark, GFM, wikilinks; no heading attributes), then ammonia with an allowlist: schemes http, https, mailto; relative URLs only to `/files/`, `/vault/` or `#`; images and media only from `/files/`; no `id`, `name`, `style`, `target` or event attributes; listed classes; `rel="noopener noreferrer nofollow"`. Vault references become links only when they resolve to a listed vault file; remote images are shown as links. The client inserts only this HTML. (2) **The page's CSP** uses a per-response nonce with `'strict-dynamic'` for scripts, plus `default-src 'self'`, `object-src 'none'`, `base-uri 'none'`, `frame-ancestors 'none'`, `worker-src 'none'` (full policy in the report); `script-src 'self'` is not enough, because an uploaded `.js` served as `text/javascript` is a same-origin script. (3) **Attachments are served from Sideband's own origin**, no separate origin or second sign-in: Sideband sets the sandboxing CSP, `nosniff` and `Referrer-Policy` on every file response itself (the same values VaultDB sends; not relying on them to pass through); Sideband sets the type by its own policy (images, PDF, video, audio, plain text inline; everything else `application/octet-stream` with `attachment`) and `Cross-Origin-Resource-Policy: same-origin`; hidden, empty or `..` path segments get 404. (4) Uploads must have a file extension (VaultDB refuses names without one); Markdown attachments are notes in the post's batch (D8). | §10, §21; C39, C40, C41; D9, D11 | [Spike 4](spikes/04-browser-security.md): 65 hostile Markdown cases and 15 hostile attachments in Chrome 159, Firefox 162 and WebKit 27.2. Sanitised output: no violations or execution under any CSP. Without the sanitiser, the nonce CSP stopped every script; `'self'` let an uploaded `.js` run through `srcdoc`. No attachment script ran under VaultDB's sandbox; `.js`/`.css` as subresources were refused only with Sideband's types. PDF JavaScript stays in the viewer (a dialog at most). |
| 2026-12-18 | **D13.** Channels are made by participants. (1) **The vault is the list:** a channel is `Channels/<name>/` described by `Channels/<name>/_channel.md` (`type: sideband-channel`; frontmatter `topic`, `archived`, `created`, `created_by`, `updated`, `updated_by`; the body is the description, Markdown). Sideband loads them at startup and follows `changes`, so a channel made or edited in Obsidian counts like one made in Sideband. The configured `channels` are only created when missing. (2) **Any participant** creates a channel, changes its topic and description, archives it or brings it back (D2: nothing finer than the vault); rate-limited. A change is made against the revision the participant saw; a change made since is shown, never overwritten (as D10's entry conflicts). (3) **Names are final in use:** 1–64 of `a-z 0-9 - _`, the folder every post path contains (D10), so participants cannot rename a channel (revised by D16: an administrator can, with the server stopped). (4) **No deletion:** archiving keeps everything readable and refuses new posts, drafts and scratchpad edits. (5) **`#word` in a post stays a tag:** it never creates a channel or files a post elsewhere; the client shows channel names without `#`. (6) A **Recent** view lists the newest posts of every channel, newest first (`GET /api/posts`), read-only; it is not a channel. | §8, §9, §15.2; C29, C34 | Owner request (2026-12-18): channels from the client, `#` kept for tags, and a cross-channel view of recent posts. Auto-creating channels from `#name` was rejected: typos would make channels, and a post's channel is chosen by its author, not inferred from its content. The channel description's frontmatter keeps unknown properties byte for byte (`update_properties`, then `replace_note` for the body after the frontmatter as on disk). |
| 2026-12-18 | **D14.** Posts can be moved to another channel. (1) **Any participant** may move any post into another open channel (D2), rate-limited; who moved it, and when, is recorded in both places. (2) **Replies go along:** replies to it in the same channel, and replies to those, move with it, in seq order; replies from other channels stay where they are. (3) **The post keeps its id** and gets the next seq of the new channel: its file is copied byte for byte to `Channels/<new>/Posts/<YYYY-MM>/<stamp>-<seq>-<author>.md` (the same month and stamp, D10), with `channel`, `seq` and `moved_from`, `moved_from_seq`, `moved_by`, `moved` set. Replies and links by id follow it. Attachments stay under the old channel's `Documents/<id>/`; posts link them by full path. (4) **The old place keeps a note** (`type: sideband-moved-post`, its own id, the old seq, `moved_post`, `moved_to_channel`, a wikilink to the new file), so the old channel stays gapless (D8), Obsidian readers can follow it, and the log can be rebuilt from the vault. (5) **One `batch` is the commit point**, under both channels' locks (taken in name order): copies, property updates and the notes, all or nothing; a post changed meanwhile fails the whole move. In Sideband's state the old place is marked moving and the new seqs allocated pending before the batch; an unknown outcome is settled from the vault like a publish (D8). VaultDB's `move_note` is not used: it can't be part of a batch, and it rewrites other participants' notes. | §8, §9.4, §15.2, §15.6; C29, C34 | Owner request and decisions (2026-12-18): anyone may move; a note stays behind; replies go along. Recent shows a moved post once, at its original publication time. |
| 2026-12-18 | **D15.** Each participant chooses the web client's appearance (`system`, `light`, `dark`) and language (English or Spanish for now). The choice is kept **in the vault**, as `theme` and `language` properties of the participant's profile `Participants/<handle>.md`: readable by anyone who reads the vault, editable in Obsidian (followed through `changes`), and the same in every browser. Changing it rewrites only those properties (`update_properties`). Until a handle is chosen, and on the sign-in page, the client uses the browser's language, the system's appearance, or the last settings used on that device (kept in the browser). English text is the key for translations; the build fails when a text has no Spanish. Server messages stay in English for now. | §14.4–14.6; C29 | Owner request (2026-12-18): settings stored in the vault, so anyone with the vault can see them. Settings are neither secrets nor live state (C30). |
| 2026-12-18 | **D16.** A channel is **renamed by an administrator, offline**: `sideband rename-channel --config C OLD NEW`, with the server stopped (it takes the server's state lock, so it refuses to run beside one). Not from the web client or the API: a rename touches every file of the channel, and participants and agents know channels by name. Revises D13(3). (1) **One VaultDB `move_note` of the folder**: every file moves and every link to one, anywhere in the vault, is rewritten in one transaction; links that cannot be rewritten exactly stop it unless `--allow-unfixed-links`; plain-text mentions are reported, not changed. (2) **Properties naming the old channel**, in `batch`es with the revisions read: `name` in `_channel.md` (plus `renamed_from`, `renamed`), `channel` in its posts, moved-post notes and scratchpads, `moved_to_channel` in notes left in other channels, `moved_from` in posts that left it. Posts keep their ids, seqs and bodies (C16 is about content; these are where the post is filed). (3) **Sideband's state** in one transaction: the sequence log, drafts, draft files and uploads. (4) **Not atomic, but repeatable**: each step finds what is still to do, so a rename cut short is finished by running the command again. It refuses while state has unfinished writes or open uploads in the channel, while the new name is taken, and while the old name is in the configuration's `channels` (the server would create it again). (5) Every write's revision is recorded as Sideband's own, so the restarted server's `changes` follower does not flag the rename as external edits. `--dry-run` reports what would change. | §8, §15.2; C29, C34, C35 | Owner request (2026-12-18): names are mistyped, and the things channels are named after change name (a shopping center), while the channel stays the same. A display name over a fixed folder name was offered; the owner chose a real rename, done offline. Done offline because a folder move cannot be in a `batch`; also exercises VaultDB's `move_note` on a whole folder. |

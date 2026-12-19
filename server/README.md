# sideband (server)

The Sideband server (PLAN.md §2, M2). One server per vault (D2). It reaches the vault only
through `vaultdb serve`'s JSON API (D1), and is reached only through LoginProxy on a Unix
socket (D11). Deployment: [`deploy/README.md`](../deploy/README.md).

```sh
cargo build --release -p sideband
sideband check --config sideband.toml     # parse the configuration, reach VaultDB
sideband serve --config sideband.toml
sideband rename-channel --config sideband.toml OLD NEW [--dry-run]   # server stopped (D16)
sideband refile --config sideband.toml [--dry-run]   # server stopped: old Documents/Versions folders (D18)
cargo test -p sideband                    # integration tests need `vaultdb` on PATH (or VAULTDB=)
```

For development without LoginProxy, a `[dev]` section adds a loopback TCP listener on which
every request carries one configured identity (see `deploy/sideband.toml.example`).

## Modules

| Module | What |
|---|---|
| `vaultdb` | Thin VaultDB client: token source, version check, error kinds (`Unsent` = nothing applied, `Transport` = unknown), `busy` retries, streamed `PUT`. |
| `state` | Sideband's SQLite: sequence log, drafts, uploads, own writes, the `changes` cursor. Rebuildable from the vault. |
| `identity`, `participants` | LoginProxy's `X-Auth-*` headers → caller; handles and `Participants/<handle>.md`, with the participant's settings (D15). |
| `layout` | Each participant's own folders and names for channels (D24), checked; kept in their profile. |
| `posts` | Publishing (D8: channel lock, gapless seqs, one `batch` as the commit point, recovery) and reading from the sequence log. |
| `uploads`, `files` | Drafts, `PUT` and tus uploads relayed to VaultDB; downloads with Sideband's type policy and protective headers (D9, D12). |
| `channels` | Channels from `Channels/*/_channel.md` in the vault, kept current from `changes`; created, changed and archived by participants (D13); their own properties and map (`geo`), and finding channels by them (D23). |
| `tiles` | Map tiles for channel maps (D23): fetched from the configured tile server with an identifying User-Agent, cached on disk outside the vault, revalidated, served stale when the tile server fails; the cache trimmed hourly. |
| `snapshot` | A channel's map as a picture in the vault (D23): `Channels/<name>/map.png`, drawn from cached tiles by one background worker when the view changes, removed with the map. |
| `rename` | Renaming a channel offline (`sideband rename-channel`, D16): VaultDB `move_note` of its folder, the properties naming it in `batch`es, the state in one transaction; repeatable, own writes recorded. |
| `edits` | Editing a post, by its author only: the text and details, at the revision seen; the earlier file kept as `Versions/<YYYY-MM>/<id>/v<n>.md`, linked from the post's `versions` (D17, D18). |
| `refile` | `sideband refile`, offline: attachment and version folders filed under channels before D18 moved to `Attachments/` and `Versions/`, one VaultDB `move_note` each (links rewritten); repeatable, own writes recorded. |
| `removals` | Deleting a post's attachment for good, by any participant: the file deleted permanently, its link removed from the post and its earlier versions, `removed_attachments` (who and when) added; one `batch` (D19). |
| `deletions` | Deleting a post, by its author only: its place kept as a note (`deleted`); its text kept as an earlier version, or deleted for good with its earlier versions and attachments (`erased`); one `batch` (D20). |
| `moves` | Moving a post, with its replies in its channel, to another channel: one `batch` under both channels' locks; the old places keep notes (D14). |
| `scratchpad` | Entries as `##` sections of one file per author; entry conflicts (D10); removed entries kept as one note each, or deleted for good (D21). |
| `documents` | A channel's documents (D22): chains of post attachments, each new version naming the one it replaces (`replaces`), checked under the channel's lock; an index rebuilt from posts' frontmatter at startup and kept current; listing and search (VaultDB `search` over Markdown versions). |
| `wiki` | A channel's wiki (D26): flat Markdown pages in `Channels/<ch>/Wiki/`, saved whole at the revision seen; earlier versions and `history.md` in `Wiki Versions/<page>/`, in the save's `batch`; retitle through VaultDB `move_note` (links rewritten), a retitle cut short finished from the history; delete keeping the last text, or for good. |
| `search` | One search for the vault (D25): posts, scratchpad entries, channel descriptions and Markdown documents in one VaultDB ranked `search`, each hit checked against the log, the channels and the document index; then every document by its files' names. |
| `render` | Untrusted Markdown → safe HTML: pulldown-cmark + ammonia, vault links resolved as Obsidian and VaultDB (D40) do: the root first, then the note's folder, `./` and `../` relative; a missing `[[./Page]]` is a `missing` link to where it would be (D12, D26). |
| `follow` | VaultDB `changes`: own writes by revision, external edits flagged or pushed. |
| `web`, `api` | Page with a nonce CSP, LoginProxy's login/logout endpoints, routes, SSE. |

## API

JSON in and out. Errors are `{"error": {"kind", "message", …}}`. Every route needs
LoginProxy's identity (401 `unauthenticated`); writes need a handle (403 `no_handle`).

| Route | |
|---|---|
| `GET /api/me` | `user_id`, `kind`, `handle` (null until chosen), `settings` (`{theme, language}`, null until a handle is chosen; each null when not chosen), `channel_layout` (`{folders, channels}`, null until a handle is chosen). |
| `PUT /api/me/settings` `{theme?, language?}` | Your settings for clients (D15): `theme` `system`, `light` or `dark`; `language` `en` or `es`. Kept as properties of your profile, `Participants/<handle>.md`. |
| `PUT /api/me/channel-layout` `{layout, previous}` | Your own folders and names for channels (D24): `layout` is `{folders: [...], channels: {<channel>: {name?, folder?}}}`, folders at most 3 deep. Made against `previous`, the layout last seen: a change since is a 409 `layout_changed` with `current`. Returns the layout as saved (parents added, entries that change nothing left out). |
| `POST /api/me/handle` `{handle}` | Choose the handle, once. 409 `has_handle`, `handle_taken`. |
| `GET /api/participants`, `GET /api/participants/{handle}` | The directory; a profile with its Markdown rendered. |
| `GET /api/channels?q=&prop=`, `GET /api/channels/{ch}` | Every channel the vault describes, archived ones too (configured ones first, then by name): `name`, `topic`, `description` (Markdown) and `description_html`, `archived`, `created`/`created_by`, `updated`/`updated_by`, `revision`, `last_seq`, `posts` (how many it holds; not the notes left where posts moved away), `properties` (its own, D23: in the order written, text as written, lists as arrays, maps as objects), `geo` (`[lat, lon, zoom]` or null; a `geo` that isn't one stays in `properties`), `map_image` (`/files/Channels/<name>/map.png` when the picture exists). The list also has `maps` (`tiles`, empty when off, `attribution`, `attribution_url`, `max_zoom`). `q`: words that must each be in the name, topic, description or a property's value; `prop=key:value` (repeatable): a property with that value, or one of a list's items; `prop=key`: one that is set; any case. |
| `POST /api/channels` `{name, topic?, description?}` | A new channel, by any participant (D13). The name is final here (an administrator renames offline, D16): 1–64 of `a-z 0-9 - _`. 409 `channel_exists` (archived ones count). |
| `PATCH /api/channels/{ch}` `{revision, topic?, description?, archived?, properties?: {set?, remove?, order?}, geo?}` | Change the topic or description, archive the channel or bring it back. `properties` (D23): values are text (one line), numbers, true/false or lists of these; new keys are 1–64 letters, digits, spaces, `_` or `-`, keys already there (made in Obsidian) keep their form; Sideband's own keys (`type`, `name`, `topic`, `archived`, `created*`, `updated*`, `renamed*`, `geo`) are refused (400); at most 100. `order`: all the channel's own keys after the change, once each, in the order to keep them; the keys from the first one out of place on are removed and set again in one `batch`, so each needs its value in `set` (400 otherwise, and for a value kept as written in Obsidian). `geo`: `[lat, lon, zoom]` (latitude −90…90, longitude wrapped, 6 decimals, zoom 0…19), `null` removes it. Only what changes is written. `revision`: the channel's as last seen; 409 `channel_changed` with `current` if it changed since. An archived channel stays readable; posts, drafts and scratchpad edits get 409 `archived`. |
| `POST /api/posts/{id}/move` `{to}` | Move a post to another open channel, by any participant (D14). Its replies in its channel, and replies to those, go along, in order, at the next seqs of `to`; each keeps its id. Each old place becomes a note (`moved: {id, channel, seq, by, at}` when listed; a moved post has `moved_from`). → `{channel, moved: [{id, from_seq, seq, path}]}`. 409 `changed` if a post of the thread changed meanwhile (nothing moved), `archived`. |
| `GET /api/posts?before=ID&limit=50&detail=` | Recent posts of every channel, newest first (by publication time); `before`: the id of the last post seen, for the next page. |
| `GET /api/channels/{ch}/posts?after=N` | Posts after seq N, oldest first ("since N"). |
| `GET /api/channels/{ch}/posts?before=N&limit=50` | The newest posts before N (default: the newest). |
| … `&detail=summary` | Without `body` and `html` (summaries first, §12). |
| `POST /api/channels/{ch}/posts` | `{body, rationale?, summary?, reply_to?, tags?, mentions?, documents?: [{name, content}], draft?, replaces?: [{file, previous}]}` → `{id, seq, path, published}`. `replaces` (D22): `file` names one of the post's attachments, the new version of the document whose current version is at path `previous`; kept in the post as wikilinks. 400 if the file isn't the post's, `previous` isn't a document's version, or the document is in another channel; 409 `not_current` with `current` (that version) if `previous` was replaced meanwhile. 409 `uploading` while a draft's upload is open; 429 `rate_limited`. |
| `GET /api/posts/{id}` | One post with `body`, `html`, `attachments` (`url`, `kind`, `view` for Markdown, and `document` when it is one of several versions of a document: `{id, version, count, current}`, D22), `replaces` (`[{file, previous}]` paths), `revision`, `edited` (when, or null), `versions` (how many earlier ones) `removed_attachments` (`[{by, at}]`, D19), `deleted` and `erased` (when, or null, D20: a deleted post has no `body`, `summary`, `tags` or `mentions`). |
| `PATCH /api/posts/{id}` `{revision, body, summary?, rationale?, tags?, mentions?}` | Edit your own post (D17): the fields given replace the text and details (absent ones are removed); attachments, `reply_to` and its place stay. `revision`: the post's as you saw it. → the post. 403 `not_author`; 409 `changed` with `current`, `moved`, `archived`. Nothing changed: nothing written. |
| `DELETE /api/posts/{id}` `{history}` | Delete your own post (D20), in archived channels too. Its place stays, as a note keeping its id, seq, author, publication time, `reply_to`, and the document versions it published (`replaces`, D22). `history: "keep"`: what it said is kept as its next earlier version, its attachments stay. `history: "erase"`: everything in its own version and attachment folders (its earlier versions and attachments, linked or not) is deleted for good too, never to `.trash/` (also from a post deleted with `keep`). → the post. 403 `not_author`; 409 `deleted` (already; or erased), `changed`, `moved`. Copies in backups: `deploy/sideband-purge`. An edit of a deleted post gets 409 `deleted`. |
| `DELETE /api/posts/{id}/attachments` `{path}` | Delete one of a post's attachments for good, by any participant, in archived channels too (D19). `path`: as the post lists it; only files in the post's own folder. The file leaves the vault without going to `.trash/`; the post and its earlier versions stop listing it; the post gets `removed_attachments` (`[{by, at}]`, never the name). → the post. 400 for another file, 404 if the post doesn't list it, 409 `changed`. Copies in backups: `deploy/sideband-purge`. |
| `GET /api/posts/{id}/versions` | Its earlier versions, oldest first: `version`, `path`, `written`, `superseded`, `rationale`, `summary`, `tags`, `body`, `html`. |
| `POST /api/channels/{ch}/drafts` | A draft id, for uploading files before publishing. |
| `GET`, `DELETE /api/drafts/{id}` | The draft's files and open uploads; discard it (its files deleted for good, D19). |
| `PUT /api/drafts/{id}/files/{name}` | Upload one file (needs `Content-Length`, ≤ 4 GiB). The name is made safe and must have an extension. |
| `DELETE /api/drafts/{id}/files/{name}` | Remove a file from the draft (deleted for good, not to `.trash/`). |
| `OPTIONS`, `POST /uploads`; `HEAD`, `PATCH`, `DELETE`, `GET /uploads/{id}` | tus 1.0 (resumable), metadata `draft` and `filename`. |
| `GET /files/{path}` | Vault files: `Range`, `rev`, `size` (thumbnails), `download`. |
| `GET /tiles/{z}/{x}/{y}.png` | A map tile (D23), from Sideband's cache or fetched from `[maps] tiles` (identified, revalidated, stale when the tile server is unreachable); `private, max-age=86400`. 404 when maps are off or no such tile; 429 per participant; 502 when never fetched and the tile server fails; 503 past `upstream_per_minute`. |
| `GET /api/documents?channel=&q=&from=&to=&author=&tag=&versions=&limit=` | Documents (D22), of one channel or of the vault: `{documents, total, activity}`. Each: `id` (its first version's path), `name`, `kind`, `channel` (its current version's post's), `created`, `updated`, `updated_by`, `summary` (the current version's post's), `tags` and `authors` (of every version's post), `count`, `current` (a version: `version`, `path`, `name`, `kind`, `removed`, `published`, `author`, `summary`, `post` `{id, channel, seq}`, `url` and `view` while it exists). `q`: ranked full-text search over current Markdown versions (`versions=all`: every version), other files by name; each hit has `match` (`path`, `version`, `heading`, `snippet` with matched words in `[brackets]`). `from`, `to`: RFC 3339 times, documents with a version published in [from, to). `author`, `tag`: with a version by them, or whose post has it. Newest first, or by relevance. `activity`: when each version of the channel's (or vault's) documents was published, for a calendar. |
| `GET /api/documents/{path}` | The document a version at `path` belongs to, with `versions` (oldest first). 404 if no document has it. |
| `GET /api/search?q=&channel=&limit=` | Search the vault, or one channel (D25): `{results, total, suggestions}`, best first, at most `limit` (default 100, at most 500). Each result has `kind`: `post` (`post` as listed, without body; `match`), `scratchpad` (`channel`, `author`; `match.heading` is the entry), `wiki` (`channel`, `page`, `match`), `channel` (`channel`, `match`) or `document` (as `GET /api/documents` lists it; its `match` has `path`, `version`, and `heading` and `snippet` for a text match or `name: true` for a match by file name). `match.snippet` has matched words in `[brackets]`. Text matches come first, in VaultDB's order, then documents by name, newest first. `suggestions`: spellings that would match, when nothing has every word. |
| `GET /api/notes/{path}` | Any note, rendered (every member reads the whole vault, D2). |
| `POST /api/render` `{markdown, channel?}` | The composer's preview. |
| `GET /api/channels/{ch}/scratchpad` | Every participant's entries, rendered, and `removed`: the entries they removed and kept (`id`, `heading`, `text`, `html`, `removed`), newest first (D21). An author with only removed entries has `path` and `revision` null. |
| `GET /api/scratchpads` | Every scratchpad with entries in the channels that aren't archived (`channel`, `author`, `modified`, `entries`), most recently changed first. Removed entries are only in the channel's own list. |
| `PUT /api/channels/{ch}/scratchpad` `{heading, text, expected?}` | Add or change one of your entries. `expected`: the text you last saw (`null`: new). 409 `entry_conflict` with `current`. |
| `DELETE /api/channels/{ch}/scratchpad` `{heading, expected?, history?}` | Remove one of your entries, in archived channels too (D21). `history: "keep"`: kept as a removed entry anyone can read; `"erase"` (the default): no copy left in the vault. → `{heading, deleted, kept}`. |
| `DELETE /api/channels/{ch}/scratchpad/removed/{id}` | Delete one of your removed entries for good (D21). 404 if it isn't yours. Copies in backups: `deploy/sideband-purge CHANNEL/HANDLE`. |
| `GET /api/channels/{ch}/wiki` | The wiki's pages (`name`, `modified`), `Home` first; `home`: whether it exists; `deleted`: names of pages deleted with their history kept. |
| `GET /api/channels/{ch}/wiki/{page}` | A page: `text` (the whole file), `html` (its body, rendered; a missing `[[./Page]]` is `<a class="missing">`), `revision`, `version` (its kept versions + 1), `path`. 404 if there is none. |
| `PUT /api/channels/{ch}/wiki/{page}` `{text, revision}` | Make a page (`revision: null`) or save one, whole, at the revision you saw (D26). The page as it was is kept as `Wiki Versions/<page>/v<n>.md` and `history.md` gets a line, in one `batch`. → the page, with `changed`. 409 `page_exists` (with `current`), `page_changed` (with `current`), `page_gone`, `name_taken` (a page or a kept history of that name, case ignored), `archived`. Names: 1–100 characters, none of `[ ] # ^ \| \ / : * " < > ?`, no leading dot, no trailing dot, no spaces at either end. |
| `POST /api/channels/{ch}/wiki/{page}/retitle` `{to, revision}` | Rename a page: VaultDB `move_note` rewrites every link to it (relative links stay relative; path links in posts too); its versions and history follow. Not `Home`, nor to `Home`. → the page under its new name, `from`, `updated_notes`, `warning` (non-null if its history is still to follow). |
| `DELETE /api/channels/{ch}/wiki/{page}` `{revision, history?}` | Delete a page, in archived channels too. `history: "keep"` (the default): its last text stays as a version, and a page made later with its name continues its history; `"erase"`: the page, its versions and history deleted for good. → `{name, deleted, kept}`. |
| `GET /api/channels/{ch}/wiki/{page}/versions` | A page's kept versions, newest first, and its `history` lines (`at`, `by`, `what`), newest first; for a page deleted with its history kept too. |
| `GET /api/channels/{ch}/wiki/{page}/versions/{n}` | One kept version: `text`, `html`. |
| `GET /api/channels/{ch}/wiki/{page}/links` | `linked_from`: the notes that link to the page (its versions left out), for the warning before a delete. |
| `GET /api/events` | SSE: `ready` (`last_seq` per channel), then `post`, `edited` (`{channel, seq, id, author}`: fetch the post again), `deleted` (`{channel, seq, id, author}`: fetch it again), `attachment_removed` (`{channel, seq, id, by}`: fetch it again), `scratchpad`, `participant`, `channel` (created or changed; fetch the list again), `moved` (`{channel, to, ids}`: posts shown in `channel` became notes; the moved posts come as `post` events of `to`), `wiki` (`{channel, page, action: saved | retitled | deleted, to?}`, in Sideband or outside it), `external`, `lagged`. Catch up with `?after=`. |
| `GET /`, `/login`, `/c/…`, `/vault/…`; `/assets/…` | The web client. |
| `POST /login`, `POST /logout` | After LoginProxy performed them: 303 to `next` (local paths only) or `/login?error=1`; JSON with `Accept: application/json`. |

# Spike 2: post and scratchpad representation

Date: 2026-12-16. Status: **concluded**; decision logged as **D10** in
`BLUEPRINT_REQUIREMENTS.md` §6.
Addresses: `PLAN.md` §2.2, M1 spike 2; blueprint §8, §9, §15; constraints C16, C19, C29,
C34; decisions D1, D8.

## Question

Should each post be its own file, or should posts be grouped (one file per channel per
day)? Compare at 10,000 posts: VaultDB query cost, readability in Obsidian, and how
friendly each is to sync tools. And for scratchpads: how is an entry identified, and what
happens when Sideband and Obsidian edit the same scratchpad at once?

## What was built (`tools/layout-lab`)

A Rust lab using store-lab's VaultDB client (see `tools/layout-lab/README.md`):

- **A deterministic workload.** 10,000 posts from one seed:
  - 90 % over 90 days in 8 channels, with `general` the busiest at 27 %;
  - 10 % as a burst of 1,000 posts in one day in `incidents`;
  - 12 participants, 0–2 mentions, 0–3 tags, 30 % replies;
  - bodies of about 1 KB, 10 % with their own headings and 5 % with a code block.
- **Two layouts, loaded with one VaultDB write per post:**
  - **per-post:** `Posts/<YYYY-MM>/<stamp>-<seq>-<author>.md`, metadata in frontmatter, as in `PLAN.md` §2.2;
  - **daily:** `Posts/<YYYY-MM>/<YYYY-MM-DD>.md`, one `##` section per post, with the id in an HTML comment, mentions as `[[links]]` and tags as `#tags`. A day's first post creates the file; later ones are `edit_body` appends. Headings in a post's body are pushed down two levels.
- **A query suite:** the same eight questions for both layouts, checked against the workload's ground truth.
- **A scratchpad test:** Sideband edits entries through VaultDB while a second writer saves the same file in place every 5–40 ms, as an editor does.

Setup: as spike 1 (Linux 6.8, NVMe on btrfs). `vaultdb` built from VaultDB `a197e6c`, with
one server per vault, over loopback.

## Results

### Writing 10,000 posts

| | per-post | daily |
|---|---|---|
| Write p50 / p95 / max | 40 / 89 / 780 ms | 34 / 131 / 497 ms |
| First 1,000 → last 1,000 posts (p50) | **11 → 68 ms** | 31 → 35 ms |
| Burst day (1,000 posts in a day), first → last 100 | 34 → 69 ms | **41 → 224 ms** (the day file grows to 1.1 MB) |
| Files | 10,000 | 721 |
| Bytes rewritten per post, p50 / p95 / max | 1.2 / 1.9 / 2.5 KB | 9 KB / 569 KB / 1.1 MB |
| Bytes written in total | **11.8 MB** | **667 MB** (57×) |
| Posts whose Markdown had to be changed | 0 | 968 (headings pushed down) |
| Index rebuild | 3.2 s (index 45 MB) | 1.7 s (index 31 MB) |
| Largest folder | 1,000 files (the burst month) | 31 files |

### Queries at 10,000 posts (median of 15 runs)

| Question | Ground truth | per-post | daily |
|---|---|---|---|
| Latest 50 in a channel, with content | 50 | 50 in 15.0 ms | 50 in 10.2 ms |
| Since seq N in a channel | 50 | 50 in 5.8 ms | 50 in 1.2 ms |
| Mentions of a participant | 616 | 616 in 7.7 ms | 616 in 102.6 ms |
| Tagged | 748 | 748 in 9.9 ms | 748 in 160.8 ms |
| Replies to a post | 4 | 4 in 4.8 ms | 4 in 33.3 ms (`grep`) |
| Post by id, with content | 1 | 1 in 3.5 ms | 1 in 49.1 ms (`grep`) |
| Posts by an author in a channel | 253 | 253 in 5.2 ms | 253 in 2.4 ms |
| Search two words in a channel | 783 posts | **783 posts** | **90 day files**: each hit is a file whose `heading` is only its best section |
| Same search, first 20 hits | | 52 ms | 27 ms |

In the daily layout, the per-post questions rebuild post boundaries from `sections` (a
window function) and join `links` or `tags` by line, or `grep` the HTML comments. A
smoke run at 300 posts also showed **false search hits**: 32 against 26, because two
words in two different posts of the same day file count as a match.

### A VaultDB cost that grows with the vault

The per-post load slowed down steadily. Measured directly:

| `create_note` (no links) | Median |
|---|---|
| Empty vault | 8 ms |
| 721 notes, ~10,000 sections (daily) | 34 ms |
| 10,000 notes, any folder | 70 ms (also after `index --rebuild`) |

At 10,000 notes, `update_properties` takes ~105 ms (29 ms in an empty vault), and
`SELECT count(*)` takes 3.9 ms (0.5 ms). The time is CPU in VaultDB: **77 ms of CPU per
write**. It doesn't depend on links or on the folder. Profiling needs root here, so it
wasn't profiled.

### Scratchpads

One file per author per channel (`Scratchpad/<author>.md`, C19). An entry is a `##`
section identified by its heading text. Sideband changes an entry with `edit_body`
`replace_section` at the revision it last saw. After a 409 it re-reads the file:

- its entry is as Sideband last wrote it → the other change was elsewhere, so it applies
  the edit again;
- otherwise → an **entry conflict**, reported and never overwritten.

| Run (≈300 Sideband updates, at 10,000 notes) | Editor saves | 409s | Applied again | Entry conflicts | Conflict copies |
|---|---|---|---|---|---|
| 1 | 1,217 | 353 | 353 | 0 | 1 |
| 2 | 1,379 | 443 | 438 | 5 | 0 |
| 3 | 1,203 | 352 | 351 | 1 | 0 |
| 4 | 1,242 | 369 | 364 | 5 | 1 |

- **No change was silently lost from the final file.** Every entry ended with the last
  value its writer meant.
- **The entry conflicts are the editor's doing.** It read the file, Sideband wrote, then
  the editor saved its stale copy over Sideband's change. Sideband saw it at its next edit
  of that entry and reported it rather than reverting. A real Obsidian reloads changed
  files, so its window is much smaller than this writer's.
- **Same entry on both sides:** an entry changed in "Obsidian", then by Sideband from the
  old revision, was refused as an entry conflict; the Obsidian text stayed.
- **Duplicate headings:** VaultDB refuses `replace_section` with 400 and names both lines
  ("2 headings are "Entry 1" (lines 11, 48); give `heading_line`").
- **Conflict copies:** VaultDB made 3 conflict copies (`agent-build.conflict.<time>.md`) over
  six runs: the four above and two whose summaries a lab bug buried (they did print entry
  conflicts). In the runs that recorded it, no successful write reported
  `preserved_external_copy`, and every 409 was a plain revision mismatch. Nothing told the
  writer.
- Sideband's update latency at 10,000 notes: p50 86–102 ms, mostly the VaultDB cost above.

### After VaultDB's fixes (V6 → D35, V7 → D36)

Re-measured with `vaultdb` built at 09:49 on 2026-12-16, before VaultDB committed the fixes
(`9dee2d7`, `c25b5b5`), and again with `4db7d79` (D37, below).

| | Before | After |
|---|---|---|
| First start of the 10,000-note vault | — | index rebuilt once, 4.2 s (new index format) |
| `create_note` at 10,000 notes, median | 70 ms | **8 ms** (p90 11–24 ms); a new folder each time: 7.6 ms |
| Loading 10,000 posts into a new vault, per 1,000 posts (p50) | 11 → 68 ms | **8.3 → 8.2 ms**, 96 s in all (was 449 s) |
| Scratchpad update at 10,000 notes, p50 | 86–102 ms | 29–31 ms |

Scratchpad runs on the fixed server: three of ~300 updates and two of ~2,000, against
~400–4,200 editor saves each. Every final file kept both writers' last values; entry
conflicts went on as before (5–28 per run, the editor's stale saves); **no conflict copy
was made**, and none was reported. With the whole-vault sync gone from each write, the
window that produced copies seems closed, so the new reporting (`preserved_external_copies`,
`error.conflict_copies`) could not be seen here; VaultDB's own live test covers it. The
client now keeps `error.conflict_copies` (`Error::conflict_copies()` in store-lab), and the
lab counts copies from both successful and failed writes.

**D37, index checkpoints off the write path.** VaultDB traced the 16–20 ms runs to two
disk flushes: the note's own fsyncs, which stay, and SQLite's checkpoint inside whichever
commit filled the log, now done on its own thread. The same 10,000-post load into a new
vault, back to back:

| | p50 | p90 | p95 | p99 | max |
|---|---|---|---|---|---|
| D35/D36 | 8.4 | 11.7 | 20.1 | 25.2 | 153 ms |
| D37, disk under outside load (IO pressure ~7 %) | 8.5 | 36.5 | 39.8 | 58.6 | 190 ms |
| D37, repeated | 9.3 | 11.6 | **13.0** | 25.8 | 128 ms |

Paced at 30 writes/s on the 10,000-note vault: p50 8.6, p90 10.9, p99 23.6, max 94 ms. So
D37 trims the tail (p95 20 → 13 ms on a calm disk); the median and p99 are the note's own
fsync and whatever else uses the disk, as VaultDB says. One run under outside disk load was
much worse; that is the host, not D37.

The three copies of the first runs all came from `edit_body`, not from one of the four
operations VaultDB found silent. They were most likely named only inside a 409's message,
which the lab didn't read, or came from the rare race VaultDB also fixed.

## Findings

1. **One file per post.** It answers every question exactly and fast, 4–15 ms. A full
   timeline page with content takes 15 ms.
2. **Grouping breaks search.** A search hit is a day file, so every day of a busy channel
   matches. Words from different posts combine into false hits, and several matching
   posts in one file collapse into one hit. Showing search results per post would mean
   Sideband re-searching inside files.
3. **Grouping changes what people wrote.** Post headings must be pushed down; 968 of
   10,000 bodies were altered, so a post is no longer byte-faithful.
4. **Grouping rewrites a lot.** Each append rewrites the whole day file: 57× the bytes,
   1.1 MB per post by the end of a busy day, with latency rising to 224 ms. Sync tools
   that copy whole files (Obsidian Sync, cloud drives, git objects) move all of it, and a
   day file is a hot spot for sync conflicts.
5. **Grouping puts published posts at risk.** In the scratchpad test, an editor saving a
   stale copy overwrote Sideband's just-written change 1–5 times per 300 updates. A day
   file open in Obsidian has the same race, and there the change lost is a published
   post. A post file is written once and never again by Sideband (C16).
6. **Grouping blurs change detection.** A `changes` entry names a day file, so Sideband
   would have to diff it to know which post was touched. With a file per post, the path
   names the post.
7. **What grouping does better.** A day can be read in one note, and there are fewer
   files: 721 against 10,000, with folders of 31 files against up to 1,000. In Obsidian,
   per-post names sort chronologically, and the frontmatter shows summary and rationale.
   A per-channel view for reading in Obsidian could be added later (for example a note
   embedding recent posts, or an Obsidian Base over the frontmatter); it is not tested
   here.
8. **The real scaling limit was VaultDB's per-write cost**, not the layout: 8 ms empty,
   70 ms at 10,000 notes, because every write re-synced the whole vault. VaultDB fixed it
   (D35): 8 ms at 10,000 notes, and by VaultDB's measurement at 100,000. Creating a new
   folder still costs one full sync (~430 ms at 100,000 notes, per VaultDB); a post's
   month folder is new once a month per channel.
9. **Scratchpad entries by heading work.** Identity is the heading text, which Obsidian
   links to (`[[agent-build#Current focus]]`). Edits from Sideband and Obsidian to
   *different* entries merge cleanly by re-reading after 409. Edits to the *same* entry
   become an entry conflict for the author. Duplicate headings are refused by VaultDB,
   and Sideband reports them. A renamed heading is an entry removed and one added.

## Feedback for VaultDB

| # | Request | Why |
|---|---|---|
| V6 | **Done** (VaultDB D35; confirmed above). **Make a write's cost independent of the vault's size.** `create_note` went from 8 ms (empty) to 70 ms at 10,000 notes, `update_properties` from 29 to ~105 ms, all of it CPU (77 ms per write), whatever the folder and with no links; still so after `index --rebuild`. `count(*)` went from 0.5 to 3.9 ms. | Finding 8: writes are serialized, so this caps posts per second for the whole vault, and it grows with the vault. |
| V7 | **Done** (VaultDB D36: `preserved_external_copies` on successful writes, `error.conflict_copies` on failed ones; no copy occurred in the re-runs). **Report every conflict copy to the writer whose write made it.** 3 copies appeared over six runs of ~300 `edit_body` calls each against ~1,200 in-place saves each; no successful write had `preserved_external_copy`, and every 409 was a plain revision mismatch. | Sideband must tell the author when their scratchpad forked. It can find copies through `changes` or `vault_info.conflict_copies`, but not which write caused one. |

## Decision

**D10**, summarised:
- **Posts:** one file per post, as in `PLAN.md` §2.2, with metadata in frontmatter and
  bodies byte for byte.
- **Scratchpads:** one file per author per channel. Entries are `##` sections identified
  by heading text. Sideband edits with `replace_section` at the last revision; on 409 it
  re-reads and re-applies if its entry is unchanged, otherwise it reports an entry
  conflict.
- **Duplicate headings and conflict copies** are reported to the author.

Details in `BLUEPRINT_REQUIREMENTS.md` §6.

## Not covered

- Obsidian itself, and real sync tools; readability is judged from the files.
- More than 10,000 posts (VaultDB measured 100,000 after D35).
- A per-channel reading view for Obsidian.

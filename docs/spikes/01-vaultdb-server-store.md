# Spike 1: the VaultDB server as Sideband's store

Date: 2026-12-15. Status: **part 1 concluded** (storage core); decision logged as
**D8** in `BLUEPRINT_REQUIREMENTS.md` §6. **Part 2 open**: proxying files to a
browser (ranges, tus, thumbnails).
Addresses: `PLAN.md` §2, §2.1, §2.5, M1 spike 1; blueprint §15, §15.6; constraints
C16, C34, C35; decisions D1, D5, D7.

## Question

Can Sideband publish through VaultDB's JSON API with exact order, no lost or
duplicated posts, and clean recovery when Sideband or VaultDB dies mid-publish?
How fast is it, how do concurrent posters and large uploads interact, and can
Sideband tell its own writes from outside edits in VaultDB's `changes`?

## What was built (`tools/store-lab`)

A Rust lab (tokio, reqwest, rusqlite) whose modules are meant to move into the
server: a thin VaultDB client, Sideband's SQLite state, the publish sequence of
`PLAN.md` §2.1 with deliberate crash points, startup reconcile, and a `changes`
follower. See `tools/store-lab/README.md`.

Setup: Linux 6.8, 12 cores, NVMe (btrfs); `vaultdb` 1.0.0 built from VaultDB
`c8683a2` (with `changes`), release builds, both on one computer over loopback.
The vault grew to ~1,800 notes during the runs.

## Results

### Publishing

| Run | Result |
|---|---|
| Sequential, 200 posts, 2 KB body | p50 **55 ms**, p95 82 ms (batch p50 38 ms; Sideband's own state ~3 ms each for allocate and mark) |
| Sequential, 200 posts + 20 KB Markdown attachment in the same batch | p50 73 ms, p95 88 ms |
| 8 posters × 50 posts, 1 channel | 400/400, **18.7 posts/s**, p50 421 ms (mostly waiting for the channel lock), 0 busy retries |
| 8 posters × 50 posts, 4 channels | 400/400, 20.1 posts/s |
| `check` after every run (1,200+ posts) | sequence log == vault: seqs contiguous, same paths and revisions |

Throughput is the same with one channel or four: the limit is VaultDB applying
writes one at a time (~50 ms per batch), so **holding a per-channel lock from
allocating the seq to the end of the batch costs nothing**, and it makes the
order of seqs the order of commits.

### Crash recovery

| Case | Outcome |
|---|---|
| Sideband exits after allocating, before writing | `reconcile`: no post on disk → seq released; the next post reuses it. **No gap.** |
| Sideband exits after the batch, before marking | `reconcile`: post on disk, id matches → published. |
| VaultDB killed (SIGKILL) during 8 concurrent posters | VaultDB rolled back the interrupted batch on restart (no partial post) and said so on stderr: `vaultdb: finished 0 and undid 1 interrupted change(s)`. After the fixes below: exactly one seq pending (the batch in flight); `reconcile` released it; log == vault. |

### Following `changes`

| Change | Seen as | Note |
|---|---|---|
| Sideband's own posts (6, partly concurrent) | own | **Reported 11–138 ms before the write returned its revision**, so they had to be held (finding 4). |
| Scratchpad file created in a shell | external → re-read and push | |
| Profile edited in a shell | external → re-read and push | |
| Post file moved by hand out of its channel | external `moved` → flag | First classified "ignore" by its new path; fixed (finding 5). |
| Attachment deleted by hand | external `deleted` → flag | |
| `vaultdb index --rebuild` while serving | `reset: true` on the next call | Rebuild while serving works. Rebuilding Sideband's view after a reset is not in the lab. |

### Large uploads (D7)

| Upload (`PUT /files`, random bytes) | Streaming | Commit | Posts to other channels meanwhile |
|---|---|---|---|
| 1,000 MB | ~3 s | ~1.5 s | normal while streaming; **one post waited 1.5 s** during the commit |
| 4,000 MB | ~12 s (~330 MB/s) | ~6 s | normal (~55 ms) while streaming; **one post waited 6.0 s** during the commit |
| 4 GiB + 1 byte | — | — | 413 in 7 ms, before reading the body |

The commit blocks every other write to the vault for **about 1.5 s per GB**.

## Findings

1. **The publish sequence holds.** Binary attachments first, then one `batch` with
   the Markdown attachments and the post as the commit point, then marking the seq.
   No lost, duplicated or misordered post in any run.
2. **Seqs can be gapless.** `PLAN.md` §2.1 expected void seqs to leave gaps. With
   the per-channel lock and settling before allocating, a pending seq is always the
   last of its channel, so a seq with no post on disk is released and reused.
3. **Two kinds of transport failure.** A refused connection means nothing was sent
   (`Unsent`: release the seq); a request sent with no readable answer is unknown
   (`Transport`: leave it pending). The first version treated both as unknown, and
   killing VaultDB left 264 pending seqs as posters kept trying. Now, under the
   channel lock, Sideband **settles any pending seq of the channel before allocating
   a new one**, and refuses to publish while it can't; channels stay consistent.
4. **Own writes arrive in `changes` before the write returns.** Sideband records each
   path as in flight before writing and holds changes to such paths until the
   revision is known (here 11–138 ms). Matching by `origin` would not work anyway
   (other VaultDB clients share `origin: vaultdb`).
5. **A move has two ends.** The policy must look at `old_path` as well as `path`.
6. **One Sideband process per vault, enforced.** The channel lock and the settle rule
   are in-process. Separate lab processes sharing one state file settled each
   other's in-flight posts and hit SQLite lock errors (fixed with `BEGIN IMMEDIATE`).
   The server must take an exclusive lock on its state at startup.
7. **Large commits stall the vault.** ~1.5 s per GB with the write lock held. At
   4 GiB (VaultDB's limit) a post waits ~6 s. Larger uploads would have passed
   VaultDB's 10 s lock wait and made concurrent posts fail with `busy`, but 4 GiB is
   now a hard limit (D7, revised).
8. **Markdown attachments keep their own frontmatter.** A body passed to
   `create_note` without `properties` is written byte for byte, frontmatter
   included, and VaultDB indexes it (`status`, `kind` were queryable). Links in the
   post's `attachments` property resolve.
9. **`create_note` sorts properties alphabetically**, whatever order they are sent in
   (`type` ends up last). Sideband sends them in a deliberate order
   (`serde_json` `preserve_order`).
10. **Bodies are written as given.** Sideband adds the final newline.

## Feedback for VaultDB

| # | Request | Why | VaultDB's answer (2026-12-15) |
|---|---|---|---|
| V1 | **Hash and fsync an upload before taking the vault write lock**; hold the lock only to verify and rename. | Finding 7. | **Will be done.** The ~6 s stall at 4 GiB goes away for new attachments; replacing a large file still holds the lock for a while. |
| V2 | Raise or make configurable the 4 GB upload limit (16 GB for Sideband). | D7 as first decided. | **Declined:** 4 GiB (`MAX_UPLOAD`) is a hard limit. D7 is now 4 GiB, and a 413 is final. |
| V3 | `create_note` (and `batch`): **keep properties in the order given**. | Finding 9; notes are human-read artefacts (VaultDB C9). | **Will be done.** |
| V4 | Log the recovery of an interrupted transaction at startup. | I reported it as silent. | **Already exists:** `vaultdb: finished N and undid M interrupted change(s)` on `vaultdb serve`'s stderr. My mistake: I searched only the `--log` file; the captured stderr had the line after both restarts. Capture stderr in deployment. |

## Decision

**D8** (publishing protocol), summarised: per-channel lock from allocation to
marking; settle the channel's pending seq before allocating; `Unsent` releases,
`Transport` leaves pending; startup reconcile before serving; own writes by
(path, revision) with in-flight hold; one process per vault with an exclusive
lock on the state. Details in `BLUEPRINT_REQUIREMENTS.md` §6.

## Part 2 (open)

Proxying files to a browser through Sideband (axum): `Range`/`If-Range`
passthrough and video seeking, `rev=` immutable caching, `size=` thumbnails, a
tus upload of a large file from `tus-js-client`, interrupted and resumed. VaultDB
on another computer (D5) through a forwarder, to measure the extra latency.

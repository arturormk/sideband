# Spike 1: the VaultDB server as Sideband's store

Date: 2026-12-15. Status: **concluded.** Part 1 (storage core) gave **D8**, part 2
(files to a browser, VaultDB on another computer) gave **D9**; both in
`BLUEPRINT_REQUIREMENTS.md` §6.
Addresses: `PLAN.md` §2, §2.1, §2.4, §2.5, M1 spike 1; blueprint §10, §15, §15.6;
constraints C16, C34, C35; decisions D1, D3, D5, D7.

## Question

Can Sideband publish through VaultDB's JSON API with exact order, no lost or
duplicated posts, and clean recovery when Sideband or VaultDB dies mid-publish?
How fast is it, how do concurrent posters and large uploads interact, and can
Sideband tell its own writes from outside edits in VaultDB's `changes`?
Part 2: can Sideband pass attachments between browsers and VaultDB (video seeking,
caching, thumbnails, resumable uploads up to 4 GiB) without holding files in memory,
and what does VaultDB on another computer cost?

## What was built (`tools/store-lab`)

A Rust lab (tokio, reqwest, rusqlite) whose modules are meant to move into the
server: a thin VaultDB client, Sideband's SQLite state, the publish sequence of
`PLAN.md` §2.1 with deliberate crash points, startup reconcile, and a `changes`
follower. See `tools/store-lab/README.md`.

Part 2 added `tools/file-lab` (axum, using store-lab's client as a library): Sideband's
file routes in front of VaultDB, a test page driven in headless Chrome
(`browser-test.mjs`, Playwright with tus-js-client 4), and a TCP forwarder that adds
round-trip time and a bandwidth cap. See `tools/file-lab/README.md`.

Setup: Linux 6.8, 12 cores, NVMe (btrfs); `vaultdb` 1.0.0 built from VaultDB
`c8683a2` (with `changes`), release builds, both on one computer over loopback.
The vault grew to ~1,800 notes during the runs. Part 2 used `vaultdb` built from
`90fbf63` (V1 and V3 below) and Google Chrome, headless. Test media: a 120 s 1080p
H.264 MP4 (300 MB) with `moov` first and the same with `moov` last, a 60 s VP9 WebM,
a 6000×4000 JPEG and a 3000×3000 PNG with alpha.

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

### Files to a browser (part 2)

All through file-lab, which relays `GET`/`HEAD /files/<path>` with the token, passes
`rev`, `size`, `Range`, `If-Range` and `If-None-Match` up, and only a fixed list of
headers back.

| Check | Result |
|---|---|
| Ranges: `0-1023`, `-500`, past the end, stale `If-Range` | 206, 206, 416 with `bytes */size`, 200 whole: as VaultDB documents; bytes identical to reading VaultDB directly |
| `If-None-Match`, `rev=`, wrong `rev=` | 304; `immutable` caching; 409 |
| `.vaultdb/…`, `..`, missing file | 400, 400, 404 (VaultDB's checks, passed through) |
| Chrome, three page loads of an image | with `rev=`: **one request** (cached as immutable); without: 200, then 304, 304 |
| Chrome, video seeks to 50 %, 90 %, 10 % | MP4 (`moov` first and last) and WebM all played on after each seek; **22–58 ms** per seek. Each seek is a new open-ended range; Chrome reads 11–20 MB and drops it, and the drop reaches VaultDB. `moov` at the end costs one more range (metadata 134 ms instead of 7 ms). |
| Thumbnails, 6000×4000 JPEG | 0.38 s at 1024 px, 0.98 s at 2048 px, then **2 ms** from VaultDB's cache; PNG with alpha stays PNG |
| `size=256` on the MP4 | **the whole 300 MB file**, unscaled (VaultDB returns non-images unchanged) |
| 4,000 MB download | ~2.8 GB/s through file-lab (1.5–3.8 GB/s direct); file-lab's memory 14 MB, 30 MB with 8 parallel downloads (3.4 GB/s together) |

### Uploads from a browser (part 2)

tus-js-client in Chrome against Sideband's `/uploads`, 32 MB pieces. The page names
the channel, the draft and the file; file-lab builds the vault path
(`Channels/<ch>/Documents/<draft>/<file>`), creates the upload in VaultDB, keeps
VaultDB's upload id as its own with the owner in SQLite, and relays each piece.

| Run | Result |
|---|---|
| 4 GiB + 1 byte | 413 from Sideband in 0.1 s, nothing forwarded; tus-js-client did not retry |
| **Exactly 4 GiB** (MP4 padded with random bytes); **file-lab killed at 35 %** and back 2 s later; **tab closed at 70 %**, a new tab resumed | **Committed in 14.1 s, byte-identical.** After the restart, `HEAD` showed VaultDB had kept 25 MB of the piece in flight and the client went on from there; the new tab found the upload in `localStorage` and resumed after 15 MB of its piece. 128 `PATCH`es. The last one took 4.2 s: VaultDB making the file durable and hashing it before the commit. |

### Large uploads after V1 (part 2)

The same as part 1's 4,000 MB run, with `90fbf63`: a 4 GiB `PUT` while posting to
another channel every 0.25 s. Posts stayed at ~57 ms while the file streamed and took
**at most 0.38 s** during the commit (0.16–0.38 s for about 2 s), against one post
waiting **6.0 s** before.

### VaultDB on another computer (part 2)

file-lab's `delay` forwarder between the labs and VaultDB (`--rtt-ms`, `--mbit`).

| Link | Publish p50 | Cached thumbnail | 1 MB range | 304 | Seek in Chrome (MP4) | 300 MB down / up (tus) |
|---|---|---|---|---|---|---|
| loopback via forwarder | 59 ms | 4 ms | 6 ms | 3 ms | 39–61 ms | — |
| 1 ms, 1 Gbit/s | 61 ms | 5 ms | 12 ms | 4 ms | 47–70 ms | 124 MB/s (line rate) / 2.9 s |
| 20 ms, 200 Mbit/s | 109 ms | 27 ms | 65 ms | 25 ms | 91–133 ms | 25 MB/s (line rate) / 12.8 s |
| 60 ms, 100 Mbit/s | 160 ms | 69 ms | 148 ms | 66 ms | 191–237 ms | — |

A publish costs **one round trip** to VaultDB (traced at the forwarder: one request,
one response per post, on one kept-alive connection), so its latency is VaultDB's own
time plus one RTT. A file read costs one RTT plus the transfer. During the 20 ms runs
VaultDB's own time varied from 40 to 90 ms because the host's disk was slow to sync
after ~17 GB of test writes; Sideband's state, which also syncs, slowed the same way.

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

Part 2:

11. **Sideband proxies file bytes; it never hands out VaultDB links.** Browsers can't
    reach VaultDB (D5: it serves 127.0.0.1, and only the auth layer is exposed, D3),
    so VaultDB's signed links are of no use to them. The proxy costs little: it
    streams, holds no file in memory, and passes ranges, ETags and `rev=` caching
    through unchanged. It sends only listed headers back, VaultDB's sandboxing
    headers (`Content-Security-Policy`, `nosniff`, `Referrer-Policy`) included.
12. **`size=` only for PNG, JPEG, GIF and WebP.** For anything else VaultDB returns
    the original, so a "thumbnail" of a video downloads the video. Other files get an
    icon (or, later, a poster frame made by Sideband).
13. **Sideband chooses the upload's path.** The client names channel, draft and file;
    Sideband builds the path, checks the names and the 4 GiB limit before anything is
    forwarded, and records who owns each upload so only they can continue, query or
    cancel it. VaultDB's upload id can serve as Sideband's: the record survived a
    restart of Sideband in the middle of an upload.
14. **tus resumes after both kinds of interruption.** Sideband restarting and the tab
    closing each lost only part of one 32 MB piece. VaultDB kept what had arrived, so
    there was nothing for Sideband to recover.
15. **The last piece of a large upload is slow to answer.** VaultDB makes the file
    durable and hashes it before committing: 4.2 s for 4 GiB. Neither Chrome nor
    Sideband timed out; Sideband must not put a short timeout on relayed `PATCH`es.
16. **V1 removed the stall** (6.0 s → 0.38 s at 4 GiB), and **V3 keeps property
    order**: posts now start with `type`, `id`, `channel`, `seq`.
17. **VaultDB on another computer costs one RTT per publish and per file request**,
    and file throughput is the link's. On a LAN that is invisible (61 ms vs 59 ms per
    publish); at 60 ms RTT a publish takes ~160 ms and a seek ~200 ms, still usable.
    Nothing in Sideband needs to change for D5.

## Feedback for VaultDB

| # | Request | Why | VaultDB's answer (2026-12-15) |
|---|---|---|---|
| V1 | **Hash and fsync an upload before taking the vault write lock**; hold the lock only to verify and rename. | Finding 7. | **Done** (`90fbf63`, VaultDB D32). Confirmed in part 2: 6.0 s → 0.38 s at 4 GiB. Replacing a large file still holds the lock for a while; Sideband never replaces attachments. |
| V2 | Raise or make configurable the 4 GB upload limit (16 GB for Sideband). | D7 as first decided. | **Declined:** 4 GiB (`MAX_UPLOAD`) is a hard limit. D7 is now 4 GiB, and a 413 is final. |
| V3 | `create_note` (and `batch`): **keep properties in the order given**. | Finding 9; notes are human-read artefacts (VaultDB C9). | **Done** (`90fbf63`, VaultDB D33). Confirmed in part 2. |
| V4 | Log the recovery of an interrupted transaction at startup. | I reported it as silent. | **Already exists:** `vaultdb: finished N and undid M interrupted change(s)` on `vaultdb serve`'s stderr. My mistake: I searched only the `--log` file; the captured stderr had the line after both restarts. Capture stderr in deployment. |
| V5 | A way to ask for a thumbnail *only if* the file is a scalable image (415 instead of the original when `size` is given for anything else). | Finding 12: a client that forgets to check gets a 4 GiB "thumbnail". | **Done** (`a197e6c`, VaultDB D34): `size` on a file that isn't an image gives 415. SVG and HEIC, which VaultDB can't decode, still come back unchanged. |

## Decision

**D8** (publishing protocol), summarised: per-channel lock from allocation to
marking; settle the channel's pending seq before allocating; `Unsent` releases,
`Transport` leaves pending; startup reconcile before serving; own writes by
(path, revision) with in-flight hold; one process per vault with an exclusive
lock on the state. Details in `BLUEPRINT_REQUIREMENTS.md` §6.

**D9** (file routes), summarised: browsers get file bytes only through Sideband,
which streams them, passes ranges, ETags and `rev=` through, and returns only listed
headers; `size=` only for scalable images; uploads go to Sideband's own tus endpoint,
which chooses the vault path, refuses more than 4 GiB before forwarding, and keeps
the owner of each upload; VaultDB may be on another computer at one RTT per request.

## Not covered

- Rebuilding Sideband's view after a `reset` from `changes`.
- A real second computer: the forwarder adds delay and caps bandwidth, but has no
  loss or jitter.
- Expired drafts (`PLAN.md` M1 spike 1): binary attachments of a draft never
  published stay in `Documents/<draft>/`; cleaning them up belongs to the server.
- Agents uploading over HTTP with their credentials, and mobile browsers.

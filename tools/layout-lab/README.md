# layout-lab

Spike 2 (`docs/spikes/02-post-layout.md`): how posts and scratchpads should be laid out in
the vault. It talks to a `vaultdb serve` through store-lab's client.

## What it does

- `load --layout per-post|daily` publishes a deterministic workload (`src/workload.rs`:
  `--posts` posts from `--seed`; 90 % over 90 days in 8 channels, `general` the busiest,
  10 % as a burst in `incidents` on one day), one VaultDB write per post, and records each
  write's time and the size of the file written (`--csv`).
  - `per-post`: one file per post, `Channels/<ch>/Posts/<YYYY-MM>/<stamp>-<seq>-<author>.md`,
    everything in frontmatter (`PLAN.md` §2.2).
  - `daily`: one file per channel per day, `Channels/<ch>/Posts/<YYYY-MM>/<YYYY-MM-DD>.md`,
    each post a `##` section (`<seq> · <author> · <time>`) with its id in an HTML comment,
    mentions as `[[links]]` and tags as `#tags`. The first post of a day creates the file;
    the others are `edit_body` appends with the revision last written. Headings in a post's
    body are pushed down two levels so `##` stays the post's.
- `queries --layout …` asks both layouts the same questions (timeline with content, since
  seq N, mentions, tags, replies, by id, by author, full-text search) and prints the
  workload's ground truth next to each answer, with the median time over `--runs`.
- `scratch` tests scratchpad entries (`## <title>` sections, identified by the heading) while
  a second writer rewrites other entries of the same file directly on disk, as Obsidian
  saves: 409s, re-applied edits, entry conflicts, lost updates; then the same entry changed
  on both sides, then a duplicated heading.

## Running it

```sh
mkdir -p target/spike2/vault-a target/spike2/vault-b
vaultdb -C target/spike2/vault-a serve --port 8811 &
vaultdb -C target/spike2/vault-b serve --port 8812 &
L=target/release/layout-lab
$L --url http://127.0.0.1:8811 --vault target/spike2/vault-a load --layout per-post --csv target/spike2/load-a.csv
$L --url http://127.0.0.1:8812 --vault target/spike2/vault-b load --layout daily --csv target/spike2/load-b.csv
$L --url http://127.0.0.1:8811 --vault target/spike2/vault-a queries --layout per-post
$L --url http://127.0.0.1:8812 --vault target/spike2/vault-b queries --layout daily
$L --url http://127.0.0.1:8811 --vault target/spike2/vault-a scratch
```

`--vault` is the vault folder: the token is read from `.vaultdb/server.token` in it, and
file sizes are measured there, so the lab must run on VaultDB's computer.

## Limits of the lab

- One writer, no attachments, no channel lock (store-lab covers those).
- Obsidian itself isn't run: its saves are simulated by writing the file in place, and
  readability is judged from the files.

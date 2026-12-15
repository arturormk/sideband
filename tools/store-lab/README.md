# store-lab

Spike 1 (`docs/spikes/01-vaultdb-server-store.md`): the VaultDB server as Sideband's
store. Implements the publish sequence of `docs/PLAN.md` §2.1 against the VaultDB
JSON API (`docs/VaultDB-API.md`), recovery after crashes, following `changes`, and
the measurements in the report.

The modules are meant to be lifted into the Sideband server:

| Module | What |
|---|---|
| `vaultdb.rs` | Thin VaultDB client: token source (file or command, re-read after 401), `GET /api` version check (1.x), error kinds, `Unsent` (nothing applied) vs `Transport` (outcome unknown), bounded `503 busy` retries, streamed `PUT /files`. |
| `state.rs` | Sideband's SQLite state: drafts, the sequence log, own writes (path + revision, `NULL` while in flight), the `changes` cursor. |
| `publish.rs` | Drafts, attachments, publishing, settling pending seqs, startup reconcile. |
| `follow.rs` | The `changes` follower: own vs external by revision, held while in flight, suggested policy per path. |

The modules are also a library (`src/lib.rs`), which `tools/file-lab` uses for its VaultDB
client.

## Running

```sh
cargo build --release -p store-lab
mkdir -p target/spike1/vault && vaultdb -C target/spike1/vault serve --port 8801 &

export STORE_LAB_URL=http://127.0.0.1:8801
export STORE_LAB_TOKEN_FILE=$PWD/target/spike1/vault/.vaultdb/server.token
export STORE_LAB_STATE=$PWD/target/spike1/state.sqlite   # never inside the vault
SL=target/release/store-lab
```

| Command | What |
|---|---|
| `$SL info` | VaultDB version and note count. |
| `$SL post --channel C --author U [--summary S --rationale R --body B] [--md F.md]… [--file F]… [--crash-at after-alloc\|after-batch]` | Publish one post, with Markdown attachments (written in the post's batch) and binary ones (uploaded first). `--crash-at` exits on purpose to test recovery. |
| `$SL reconcile` | Settle pending seqs and in-flight writes from what is on disk. |
| `$SL check` | Compare the sequence log with the vault (query with `params`): seqs contiguous, same paths and revisions. |
| `$SL follow [--secs N --wait S]` | Follow `changes`; one JSON line per change, classified. |
| `$SL bench-latency [--n N --md-bytes B]` | Sequential publish latency. |
| `$SL bench-concurrent [--posters P --posts N --channels C]` | Concurrent posters, then `check`. |
| `$SL upload-delay --file BIG [--every S]` | Upload a large file while posting elsewhere; prints each post's latency. |

`--token-cmd "ssh host cat …/server.token"` replaces `--token-file` when VaultDB is
on another computer.

## Limits of the lab

- Each CLI invocation is its own process, so the per-channel lock only covers one
  process. The Sideband server is one process per vault and must refuse a second
  instance (spike report, finding 6).
- After a `reset`, the follower only reports it; rebuilding Sideband's view from a
  full query is not implemented here.

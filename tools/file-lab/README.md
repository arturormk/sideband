# file-lab

Spike 1 part 2 (`docs/spikes/01-vaultdb-server-store.md`): Sideband's file routes in front
of a `vaultdb serve`, a browser test page, and a forwarder that makes VaultDB "remote".
It uses store-lab's VaultDB client (`store_lab::vaultdb`) as a library.

## What it does

`file-lab serve` stands in for the part of the Sideband server that moves file bytes:

- `GET`/`HEAD /files/<path>`: relayed to VaultDB with the token. Passes `rev` and `size`,
  and the `Range`, `If-Range` and `If-None-Match` request headers; streams the answer
  back with a fixed list of headers (type, length, ranges, ETag, caching, VaultDB's
  sandboxing headers, `X-VaultDB-Revision`, `X-VaultDB-Scaled`). Nothing is buffered.
- `/uploads`: Sideband's own tus 1.0 endpoint. `OPTIONS` is answered locally
  (`Tus-Max-Size` 4 GiB). `POST` takes `channel`, `draft` (a ULID) and `filename` in
  `Upload-Metadata`, checks them and `Upload-Length` (more than 4 GiB: 413, nothing
  forwarded), creates the upload in VaultDB at `Channels/<ch>/Documents/<draft>/<file>`,
  and records VaultDB's upload id with its owner in SQLite (`--state`). `HEAD`, `PATCH`,
  `DELETE` and `GET /uploads/<id>` are relayed for the owner only (others get 404).
- `/web/`: the test page (`web/index.html`); `/vendor/`: tus-js-client's `dist`.
- Identity is `X-Sideband-User` (D3). `--dev-user` fills it in when absent, **for the lab
  only**, because there is no auth layer in front here.
- One JSON line per request in `--log`: status, time to first byte, bytes, and whether
  the client went away early (`aborted`).

`file-lab delay --listen A --to B --rtt-ms N [--mbit M]` forwards TCP from A to B, adding
half the RTT each way, one more RTT when a connection opens, and an optional bandwidth
cap. `DELAY_TRACE=1` prints every chunk it relays.

## Running it

Needs a scratch vault served by `vaultdb serve` (see `tools/store-lab/README.md`), and for
the browser tests Node with `tus-js-client@4` and `playwright-core` installed in a folder
under `target/`, plus Google Chrome (`/usr/bin/google-chrome`, or `CHROME=`), which plays
H.264.

```sh
mkdir -p target/spike1/web && (cd target/spike1/web && npm init -y && npm i tus-js-client@4 playwright-core)
. target/spike1/env.sh        # STORE_LAB_URL, STORE_LAB_TOKEN_FILE (store-lab README)
target/release/file-lab serve --listen 127.0.0.1:8802 --dev-user arturo \
  --state target/spike1/file-lab.sqlite --log target/spike1/file-lab.log \
  --vendor target/spike1/web/node_modules/tus-js-client/dist
```

Then open `http://127.0.0.1:8802/` to upload by hand, or drive it:

```sh
# Seek in three videos and check caching; <folder> holds video.mp4, video-tail.mp4,
# video.webm, photo.jpg and alpha.png (made with ffmpeg, see the spike report).
WEB_DIR=target/spike1/web node tools/file-lab/browser-test.mjs media <folder>

# Upload from the browser; restart Sideband at 35 % and close the tab at 70 %.
WEB_DIR=target/spike1/web node tools/file-lab/browser-test.mjs upload big.mp4 \
  --chunk-mb 32 --kill-at 0.35 --kill-cmd "<script that restarts file-lab>" --close-at 0.7

# VaultDB 20 ms away on a 200 Mbit/s link.
target/release/file-lab delay --listen 127.0.0.1:8803 --to 127.0.0.1:8801 --rtt-ms 20 --mbit 200
```

`--kill-cmd` runs through a shell: it is the operator's own command.

## Limits of the lab

- No drafts: the real server checks that the draft exists and belongs to the user.
- No auth layer, so `--dev-user`; no TLS.
- Upload records are never cleaned up; VaultDB expires unfinished uploads after 24 hours.

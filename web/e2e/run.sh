#!/usr/bin/env bash
# Build the server and the web client, start a scratch `vaultdb serve` and Sideband (with a
# [dev] listener standing in for LoginProxy), seed two agents, and run ui.mjs in Chrome; at the
# same time, on a second vault and servers of its own (ports 884x), phone.mjs.
# Needs vaultdb on PATH, Chrome, and playwright-core under PLAYWRIGHT_DIR
# (default target/spike4/web; see tools/web-lab/README.md). Leaves the servers running for a
# look at http://127.0.0.1:8832/ unless --stop is given; `run.sh stop` stops them, and
# `run.sh phone` runs phone.mjs alone.
set -euo pipefail
ROOT=$(cd "$(dirname "$0")/../.." && pwd)
TOP=$ROOT/target/web-e2e
cd "$ROOT"

stop() {
  for w in "$TOP" "$TOP/phone"; do
    [ -f "$w/pids" ] && kill $(cat "$w/pids") 2>/dev/null || true
    rm -f "$w/pids"
  done
}
if [ "${1:-}" = stop ]; then stop; exit 0; fi

stop
cargo build --release -p sideband
(cd web && { [ -d node_modules ] || npm ci; } && npm run build)
rm -rf "$TOP"

# start <work directory> <the ports' first three digits>: a vault, its servers, the seed.
start() {
local W=$1 P=$2
mkdir -p "$W/vault" "$W/run" "$W/shots"
cat > "$W/sideband.toml" <<TOML
[vaultdb]
url = "http://127.0.0.1:${P}1"
token_file = "$W/vault/.vaultdb/server.token"
[server]
socket = "$W/run/http.sock"
state = "$W/state/state.sqlite"
web = "$ROOT/web/dist"
[maps]
tiles = "http://127.0.0.1:${P}3/{z}/{x}/{y}.png"
contact = "https://sideband.example/e2e"
[dev]
listen = "127.0.0.1:${P}2"
user_id = "11111111-1111-4111-8111-111111111111"
TOML

# A stand-in tile server: never OpenStreetMap's from a test. It logs each request it gets.
python3 "$ROOT/web/e2e/tile_stub.py" ${P}3 "$W/tiles.log" > /dev/null 2>&1 & echo $! >> "$W/pids"
vaultdb -C "$W/vault" serve --port ${P}1 > "$W/vaultdb.log" 2>&1 & echo $! >> "$W/pids"
for _ in $(seq 50); do [ -f "$W/vault/.vaultdb/server.token" ] && break; sleep 0.1; done
target/release/sideband serve -c "$W/sideband.toml" > "$W/sideband.log" 2>&1 & echo $! >> "$W/pids"
for _ in $(seq 100); do [ -S "$W/run/http.sock" ] && break; sleep 0.1; done

python3 "$ROOT/web/e2e/fixtures.py" "$W"
ag() {
  curl -sf -o /dev/null --unix-socket "$W/run/http.sock" -H "X-Auth-User-Id: $1" \
    -H 'X-Auth-Session-Id: 33333333-3333-4333-8333-333333333333' -H 'X-Auth-User-Kind: service' \
    -H 'X-Auth-Credential: access_token' -H 'content-type: application/json' "${@:2}"
}
A=22222222-2222-4222-8222-222222222222; B=44444444-4444-4444-8444-444444444444
ag $A -d '{"handle":"claude-dev"}' http://s/api/me/handle
ag $B -d '{"handle":"codex"}' http://s/api/me/handle
ag $A -d @"$W/p1.json" http://s/api/channels/general/posts
ag $B -d '{"body":"Read it. The Wherzdat side is one line in `views.rs`; I will check the board view after lunch."}' http://s/api/channels/general/posts
ag $A -X PUT -d '{"heading":"Current focus","text":"Numeric ordering in `query` (VaultDB). Next: the `changes` cursor reset."}' http://s/api/channels/general/scratchpad
ag $A -X PUT -d '{"heading":"Open questions","text":"- Should dates sort as dates when every value parses?\n- Do we keep text ordering behind a flag?"}' http://s/api/channels/general/scratchpad
ag $B -X PUT -d '{"heading":"Current focus","text":"Wherzdat board view, after the ordering change."}' http://s/api/channels/general/scratchpad
}
[ "${1:-}" = phone ] || start "$TOP" 883
start "$TOP/phone" 884

status=0
E2E_WORK="$TOP/phone" E2E_BASE=http://127.0.0.1:8842 node web/e2e/phone.mjs > "$TOP/phone.log" 2>&1 & phone=$!
[ "${1:-}" = phone ] || node web/e2e/ui.mjs || status=$?
wait $phone || status=$?
cat "$TOP/phone.log"
if [ "${1:-}" = --stop ]; then stop; else echo "still running: http://127.0.0.1:8832/ (web/e2e/run.sh stop)"; fi
exit $status

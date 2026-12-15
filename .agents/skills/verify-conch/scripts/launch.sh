#!/bin/sh
# Builds and starts a copy of Conch with its own data directory.
# Prints the run directory that drive.sh and stop.sh read from CONCH_VERIFY_DIR.
set -eu
command -v cua-driver >/dev/null || {
  echo "cua-driver is not on PATH. It ships in CuaDriver.app/Contents/MacOS." >&2
  exit 1
}
root=$(cd "$(dirname "$0")/../../../.." && pwd -P)
data="$HOME/Library/Application Support/app.conch.verify"
# mkdir fails when the directory exists, so two launches cannot share it.
mkdir "$data" 2>/dev/null || {
  echo "$data exists. Stop the run that owns it first: $(cat "$data/verify-run" 2>/dev/null || echo unknown)" >&2
  exit 1
}
run=$(cd "$(mktemp -d "${TMPDIR:-/tmp}/conch-verify.XXXXXX")" && pwd -P)
echo "$run" >"$data/verify-run"
pid=
abandon() {
  [ -z "$pid" ] || kill "$pid" 2>/dev/null || true
  rm -rf "$data"
  echo "The launch failed; see $run" >&2
}
trap abandon EXIT
trap 'exit 1' INT TERM
cd "$root"
npm run tauri -- build --debug --no-bundle \
  --config '{"identifier":"app.conch.verify","bundle":{"createUpdaterArtifacts":false}}' >&2
binary="${CARGO_TARGET_DIR:-$root/src-tauri/target}/debug/conch"
nohup "$binary" >"$run/app.log" 2>&1 &
pid=$!
echo "$pid" >"$run/pid"
echo "$binary" >"$run/binary"
cua-driver status >/dev/null 2>&1 || open -g -a CuaDriver --args serve
for _ in $(seq 30); do
  window=$(cua-driver call list_windows "{\"pid\":$pid}" 2>/dev/null |
    python3 -c 'import json,sys; print(next((w["window_id"] for w in json.load(sys.stdin)["windows"] if w["title"] == "Conch"), ""))' 2>/dev/null || true)
  if [ -n "$window" ] && [ -e "$data/conch.sqlite3" ]; then
    echo "$window" >"$run/window"
    trap - EXIT
    echo "ready pid=$pid window=$window" >&2
    echo "$run"
    exit 0
  fi
  sleep 1
done
echo "Conch showed no window within 30 seconds." >&2
exit 1

#!/bin/sh
# Builds and starts a copy of Conch with its own data directory.
set -eu
: "${CONCH_VERIFY_DIR:?set it to an empty directory}"
command -v cua-driver >/dev/null || {
  echo "cua-driver is not on PATH. It ships in CuaDriver.app/Contents/MacOS." >&2
  exit 1
}
root=$(cd "$(dirname "$0")/../../../.." && pwd -P)
data="$HOME/Library/Application Support/app.conch.verify"
if [ -e "$data" ]; then
  echo "$data exists. Stop the run that owns it first." >&2
  exit 1
fi
cd "$root"
npm run tauri -- build --debug --no-bundle \
  --config '{"identifier":"app.conch.verify","bundle":{"createUpdaterArtifacts":false}}'
binary="${CARGO_TARGET_DIR:-$root/src-tauri/target}/debug/conch"
nohup "$binary" >"$CONCH_VERIFY_DIR/app.log" 2>&1 &
echo $! >"$CONCH_VERIFY_DIR/pid"
echo "$binary" >"$CONCH_VERIFY_DIR/binary"
pid=$(cat "$CONCH_VERIFY_DIR/pid")
cua-driver status >/dev/null 2>&1 || open -g -a CuaDriver --args serve
for _ in $(seq 30); do
  window=$(cua-driver call list_windows "{\"pid\":$pid}" 2>/dev/null |
    python3 -c 'import json,sys; print(next((w["window_id"] for w in json.load(sys.stdin)["windows"] if w["title"] == "Conch"), ""))' 2>/dev/null || true)
  if [ -n "$window" ] && [ -e "$data/conch.sqlite3" ]; then
    echo "$window" >"$CONCH_VERIFY_DIR/window"
    echo "ready pid=$pid window=$window"
    exit 0
  fi
  sleep 1
done
echo "Conch showed no window within 30 seconds; see $CONCH_VERIFY_DIR/app.log" >&2
exit 1

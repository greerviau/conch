#!/bin/sh
# Stops the copy launch.sh started and removes its data.
# Removes nothing unless the data directory names this run as its owner.
set -eu
: "${CONCH_VERIFY_DIR:?set it to the directory launch.sh printed}"
data="$HOME/Library/Application Support/app.conch.verify"
run=$(cd "$CONCH_VERIFY_DIR" && pwd -P)
case "$(basename "$run")" in
conch-verify.*) ;;
*)
  echo "$run is not a directory launch.sh made. Nothing was removed." >&2
  exit 1
  ;;
esac
if [ "$(cat "$data/verify-run" 2>/dev/null)" != "$run" ]; then
  echo "$data belongs to another run. Nothing was removed." >&2
  exit 1
fi
pid=$(cat "$run/pid")
command=$(ps -p "$pid" -o command= || true)
if [ -n "$command" ]; then
  if [ "$command" != "$(cat "$run/binary")" ]; then
    echo "Process $pid is not the copy this run started: $command. Nothing was removed." >&2
    exit 1
  fi
  kill "$pid"
  while ps -p "$pid" >/dev/null; do sleep 0.2; done
fi
rm -rf "$data" "$run"
echo "stopped"

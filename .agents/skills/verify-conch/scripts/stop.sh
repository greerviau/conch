#!/bin/sh
# Stops the copy launch.sh started and removes its data.
set -eu
pid=$(cat "$CONCH_VERIFY_DIR/pid")
if [ "$(ps -p "$pid" -o command=)" = "$(cat "$CONCH_VERIFY_DIR/binary")" ]; then
  kill "$pid"
  while ps -p "$pid" >/dev/null; do sleep 0.2; done
fi
rm -rf "$HOME/Library/Application Support/app.conch.verify" "$CONCH_VERIFY_DIR"
echo "stopped"

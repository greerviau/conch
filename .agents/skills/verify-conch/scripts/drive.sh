#!/bin/sh
# drive.sh <script.js> [screenshot.png]: runs a script against the Conch window.
set -eu
pid=$(cat "$CONCH_VERIFY_DIR/pid")
window=$(cat "$CONCH_VERIFY_DIR/window")
python3 - "$1" "$pid" "$window" <<'PY' | cua-driver call run_script |
import json, sys
script, pid, window = sys.argv[1:]
head = f"const app = await cua.getApp({{ pid: {pid}, windowId: {window} }});\n"
print(json.dumps({"script": head + open(script).read(), "timeout_ms": 90000, "max_calls": 400}))
PY
  python3 -c '
import json, sys
result = json.load(sys.stdin)
if not result.get("ok"):
    sys.exit(json.dumps({k: v for k, v in result.items() if "screenshot" not in k}, indent=1))
print(json.dumps(result.get("value", result.get("result")), indent=1))
'
if [ $# -gt 1 ]; then
  cua-driver call get_window_state \
    "{\"pid\":$pid,\"window_id\":$window,\"include_accessibility_tree\":false,\"screenshot_out_file\":\"$2\"}" >/dev/null
fi

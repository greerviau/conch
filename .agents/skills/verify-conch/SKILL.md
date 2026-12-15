---
name: verify-conch
description: Launch a separate copy of the Conch desktop app on macOS with empty data, drive its window the way a user does, and capture evidence. Use to prove an interface or settings change in the running app.
---

# verify-conch

Conch is a Tauri desktop app. Its main surface is the 1040x800 window. The others are the menu bar icon, the global shortcut, and the floating recording indicator.
The recipe runs on macOS and drives the window through accessibility with [Cua Driver](https://github.com/trycua/cua), which needs Accessibility and Screen Recording access. `cua-driver permissions status` reports both.

## Launch

```sh
CONCH_VERIFY_DIR=$(.agents/skills/verify-conch/scripts/launch.sh)
export CONCH_VERIFY_DIR
```

It builds a debug copy with the identifier `app.conch.verify`, so its data directory is separate from an installed Conch and both can run at once. It is ready when the script prints `ready`, the process ID, and the window ID.
The script makes the run directory, prints its path, and records it as the owner of the data directory.
A launch stops when that data directory exists, and one that fails removes it again.

The copy registers the default shortcut too, so avoid pressing Command + Shift + Space while it runs.

## Doctor

```sh
.agents/skills/verify-conch/scripts/drive.sh .agents/skills/verify-conch/scripts/doctor.js
```

It returns the window's headings and status. A fresh copy shows Dictation and Setup needed.

`scripts/scroll.js`, run the same way, checks that a long mapping list scrolls while the page's heading, tabs, and Add mapping stay in place. Unit tests cannot check that, because jsdom has no layout. Run it after a change to `src/style.css`.

## Drive

Write a JavaScript file and pass it to `drive.sh`, with a PNG path as the second argument to capture the window afterwards:

```js
await app.click({ role: "button", name: "Vocabulary" });
await app.click({ role: "button", name: "Add mapping" });
await app.typeText("git hub");
return (await app.query({ role: "textfield" })).map((f) => f.value);
```

`app` is the Conch window. `cua-driver describe run_script` lists its methods. Address elements by role and accessible name.
Type with `typeText` and `pressKey("tab")`. `setValue` on a text field also writes into the field that has focus, because WebKit refuses the first write.

Check saved settings in the database, read-only:

```sh
sqlite3 -readonly "$HOME/Library/Application Support/app.conch.verify/conch.sqlite3" "select * from settings"
```

[features/README.md](features/README.md) maps the features.

## Evidence

Write screenshots and script output to a directory outside the checkout and outside `CONCH_VERIFY_DIR`.

## Cleanup

```sh
.agents/skills/verify-conch/scripts/stop.sh
```

It stops the recorded process, then removes the copy's data directory and `CONCH_VERIFY_DIR`. It refuses, and removes nothing, when the data directory belongs to another run or the process is not the debug copy.

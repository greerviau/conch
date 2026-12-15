# Computer use

## Sub-features

Setup (Claude Code, Cua Driver, its two permissions, the switch), Controls (the widget shortcut), Permissions (access for all apps and rules for one), the widget preview, and the widget.

## How to reach it

`Computer use` in the sidebar, then a tab. The widget opens with `Open widget` or Command + Shift + K, once computer use is on.

## Driving it

Click `Turn on computer use` on Setup. `Open widget` appears, and `computer_use.enabled` is true in the database.
Click `Permissions`, type an app name in `App name`, click `Restrict app`, then `Save changes`. The rule is in `computer_use.apps`.
The widget is a second window of the copy, `Conch computer use`. Type in `Request` and press Return. Use a harmless request in TextEdit, because it works in the real apps of this Mac and sends window text to Anthropic.

## Gotchas

Turning it on needs Claude Code and Cua Driver with both permissions. The page names what is missing.
The copy takes Escape from every app while a request runs.
The copy registers the same widget shortcut as an installed Conch that has computer use on. One of them then reports that the shortcut is in use.
Allow a key, such as Delete, with `Allow once` and read the document afterwards. The widget has the keyboard at that moment, so a key that reaches the widget changes nothing in the app and the step still looks done.
An app whose windows are all on another Space cannot be read. The widget says that it could not open it.

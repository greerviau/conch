# Computer use

## Sub-features

Setup (the assistant and its model, your context, Cua Driver, its two permissions, the switch), Controls (the widget shortcut, Keep mic open, while you speak, Jev, wake words and their files, the size of answers, pointing, spoken answers, the widget's position, Clear answers), Permissions (access for all apps and rules for one), and the widget.

## How to reach it

`Computer use` in the sidebar, then a tab. The widget opens with `Open widget`, Command + Shift + K, or a wake word, once computer use is on. The last two listen at once.

## Driving it

Check the assistant and model under `Connection` and the driver and permissions under `Mac access`. Click `Turn on computer use` on Setup. `Open widget` appears, and `computer_use.enabled` is true in the database.
Click `Permissions`. Under `Ask before`, type an app name in `App name`, click `Add app`, then `Save changes`. The rule is in `computer_use.apps`.
The widget is a second window of the copy, `Conch computer use`. Type in `Request` and press Return. Use a harmless request in TextEdit, because it works in the real apps of this Mac and sends window text to the assistant's provider.
To speak, press Command + Shift + K and play the request with `say`. It is sent after 0.9 s of silence. With `computer_use.wake` or `computer_use.keep_open`, play it through another output than the default one, because echo cancellation removes that one: `say -a "MacBook Air Speakers" "Hey Jarvis, ..."`.
To test without a microphone, let `hear` in `listen.rs` send the samples of a file for the time of the test.
While the mic is kept open, say something for another person: the widget shows the words and then what was there before. Then say "mute", "unmute", "stop listening", and "close".
Choose other settings in the database of the stopped copy (`computer_use`), because the driver cannot open a pop-up list of the page.
Under `Controls`, check that `Wake word` has its own line. In the separate `openWakeWord files` group, click `Add .onnx file`, press Command + Shift + G, and type its path. It downloads two models the first time.
To test an approval while something plays, open a page with a playing `audio` element, ask for a press of the space bar, and click `Allow once` with the mouse. "Pause the video" needs no approval.
For a long approval, scroll `Window fields` to its last line. Check the action, app and window, reason, and any partial-window warning.
To test a spoken approval, set `approval` to `phrase` or `yes` in the database. The widget then says "Or say ..." under the question, and the microphone is on only while it asks.
To test sending in a chat, use a window of your own with a ticking time and lines that keep arriving, and wait some seconds before `Allow once`.
Ask it to circle something, and list the windows of the copy: each circle is a window of its own.

## Gotchas

The first reading of the widget after a start returns no elements, so read it once before the first press.
Turning it on needs the assistant and Cua Driver with both permissions. The page names what is missing.
The copy takes Escape from every app while a request runs.
The copy registers the same widget shortcut as an installed Conch that has computer use on. One of them then reports that the shortcut is in use.
Allow a key, such as Delete, with `Allow once` and read the document afterwards. The widget has the keyboard at that moment, so a key that reaches the widget changes nothing in the app and the step still looks done.
An app whose windows are all on another Space cannot be read. The widget says that it could not open it.

# Using Conch

## Setup

The Dictation page shows the setup checklist. Its first step has a Language menu, a menu of the recognition models offered for that language, and a button that names the selected model, for example Download Small (English), 487.6 MB.
English and Small (Whisper small.en, 487.6 MB) are the defaults for a new install. Picking another language or model there saves it to the active profile at once.
Once a model is installed the step names it and offers Change model.
Enable microphone access and automatic paste from the same checklist.
While Automatic paste is off under Options on the Dictation page, the paste step becomes Clipboard delivery and asks for nothing.
Conch reports permission status when you return from System Settings.
The optional S1-mini by Superwhisper download enables managed Enhanced cleanup.
Conch verifies model size and SHA-256 before installation.
Model files remain in Conch's local application data directory.

## Profiles

A profile holds the choices a recording uses: the recognition language and model, Enhanced cleanup, the repositories that supply context, and Auto-accept.
A new install has one profile, Default, and with one profile Conch shows its name only on the Profiles tab.
Profiles is a tab of the Dictation page, next to Dictate and Options.
Settings saved before profiles existed load as the Default profile with the language, model, Enhanced cleanup, selected repositories, and Auto-accept they held.
On the Profiles tab, click Add profile, then set its name, language, model, cleanup, repositories, and Auto-accept, and click Save changes. Duplicate copies a profile, Make active makes it the one recordings use, and Delete profile removes it. The last profile cannot be deleted.
The shortcut, activation mode, Automatic paste, and floating indicator under Options on the Dictation page, the microphone in Settings, and the hesitation tokens and excluded terms in Vocabulary, apply to every profile. The local cleanup endpoint is on the Profiles tab and also applies to every profile.
With more than one profile, switch the active profile from any of these:

- The Active profile menu on the Dictation page.
- Profile in the menu bar icon's menu. Its submenu lists the profiles with a check on the active one and ends with Edit Profiles..., which opens the Profiles tab.
- The recording indicator while you record. Click the profile name after the time to list the profiles, then click one.
  A switch during a recording applies to that recording: Conch recognizes what you already said again with the new profile while you keep speaking, so the result is the same as if you had started with it. Switching late in a long recording can add a few seconds after you stop.
  A profile whose model is not downloaded cannot be chosen during a recording. Choose it between recordings and the Dictation page asks for the download.
  Once you stop, the profile cannot change until the result is ready.
  The Dictation page also shows the active profile's model, cleanup, and number of repositories, and whether the transcript leaves this device. Ticking a repository under Context there changes that profile's repositories.
  A repository you add supplies context to the active profile only. Tick it in other profiles on the Profiles tab.

## Choosing a recognition language

Each profile has a Language menu on the Profiles tab, with English first and then every language in the Whisper language table (100 entries including English), sorted by name.
English is the default, and settings saved before the menu existed load as English.
Auto-detect is the first entry of the menu. It lets the recognizer detect the language, and the menu offers it while a multilingual model exists. Choosing it keeps a multilingual model, and otherwise selects Small.
With Auto-detect, the first chunk of a recording that has speech is recognized with detection, and the rest of that recording reuses the language it found, because short chunks are often misdetected. The next recording detects again.
Auto-detect is less reliable for recordings under a few seconds. On synthetic speech in eight languages, Small identified the language of 48 of 48 sentences of 1.6 s or longer but only 38 of 48 phrases under 1.6 s, and a misdetected chunk comes back in the wrong language. Choose a language in the profile when you can.
Auto-detect also turns off hesitation-token removal, spelled-letter matching, and managed Enhanced cleanup, each of which needs a known language.
The recognition hint still goes to the recognizer with Auto-detect. It does not affect which language is detected, because the recognizer detects from the audio before it reads the hint.
The Recognition model menu lists only the models offered for the chosen language. English offers the English-only Tiny, Base, and Small in place of the multilingual ones, plus Large Turbo.
Changing the language keeps the current model when it is offered for the new language. Otherwise English selects the English-only model of the same size, or Small (English), and other languages select Small.
A profile saved with a model not offered for its language loads with the English-only model of the same size for English, and otherwise with the smallest model offered, and Dictation asks for its download.
An English profile that used multilingual Tiny, Base, or Small before English offered only the English-only models loads with the English-only one, so Dictation asks for that download even though the multilingual model is on disk.
Conch sends the language with each recognition request, so a change takes effect on the next recording without restarting the recognizer.
A recording uses the language and model of the active profile, including one you switch to during the recording, and Retry recognizes the kept recording the same way.
The interface stays in English.
Conch makes no accuracy claim per language: Whisper's error rates differ widely between languages.
Mixed speech, such as prose in one language with English identifiers, was measured on five synthetic sentences only, and human code-switching was not measured.

## Choosing a recognition model

Each profile has a Recognition model menu. For English it lists the English-only models Tiny (77.7 MB), Base (148.0 MB), and Small (487.6 MB), and Large Turbo (574.0 MB, quantized q5_0). For any other language or Auto-detect it lists the multilingual models Tiny, Base, Small, and Large Turbo, with the same sizes.
English-only models recognize English alone. Multilingual Tiny, Base, and Small recognize 99 languages, every one in the table but Cantonese. Large Turbo recognizes all 100, so choosing Cantonese selects it.
Larger models make fewer errors and take longer to finish after you stop speaking.
The menu shows Installed in place of the size for a model on disk.
Under the menu, the selected model shows Installed, a Download button, or a progress bar. Conch has no separate list of models.
Enhanced cleanup shows the same status for S1-mini once Managed S1-mini is chosen.
Dictation asks for the download until the active profile's model is installed.
Saving a different model stops the idle recognizers, and the next recording starts a fresh one. Profiles with different models each keep their recognizer running until it has been idle for 10 minutes.
Retry recognizes the kept recording with the model the recording ended with.

Every recognition model download also installs the 0.9 MB Silero voice detection model.
The recognizer skips audio that voice detection classifies as silence or noise, so a pause or room noise after you stop speaking does not turn into words such as "Thank you."
Copies that installed Tiny before this model existed keep Tiny and show Download Voice detection (Silero), 0.9 MB once to fetch it.

## Cleanup

Basic cleanup always runs. It removes the hesitation tokens and repairs the spacing and punctuation around them.
Each recognition language has its own list. English starts with `um` and `uh`, and every other language starts empty, because a shared list would delete real words: `um` is a Portuguese article and a German preposition. Cleanup words in Vocabulary edits them: pick a language, then type its tokens. It starts at the active profile's language, or at English when the profile uses Auto-detect.
A hesitation list saved before languages existed loads as the English list.
Auto-detect removes no hesitation tokens.
Leave Hesitation tokens blank and Basic cleanup leaves the transcript exactly as recognized.
Excluded literal terms stay as dictated.
Enhanced cleanup is Disabled until you choose Managed S1-mini, Claude Code, Codex, or Local endpoint in a profile.
Claude Code and Codex are command-line assistants you install and sign in to yourself. Conch runs the one you choose once for each part of a dictation, and it uses your own account. Conch stores no API key and reads no credentials.
If the assistant is not installed or not signed in, Conch uses Basic cleanup and the result status says so. The profile shows whether it is installed.
In four short dictations each on an M1 Mac, Claude Code took about 1.7 seconds and Codex about 4 to 12. Managed S1-mini is faster, so prefer it for English.
Claude Code offers a model choice that every profile shares, with Claude Haiku 5.5 as the default. Codex uses GPT-6 Luna.
Conch runs both without your own settings, but Codex still reads its global `AGENTS.md`, which can affect the result.
Conch rejects an assistant's reply that loses more than half of the words, changes their order, or adds more than one new word in four, and uses Basic cleanup. One new word is always allowed, so a very short answer to a dictated question can still get through.
Local endpoint takes an OpenAI-compatible chat-completions endpoint on this device. The endpoint and its model are shared by every profile that uses it.
Managed S1-mini asks for the 484 MB download; until it is installed, Conch uses Basic cleanup.
Managed S1-mini supports English only. For any other language and for Auto-detect, Conch uses Basic cleanup, the result status says so, and the profile shows the reason. Every other choice works in every language.
With Enhanced cleanup on, Conch cleans each finished chunk while you keep speaking, one at a time.
After you stop, it recognizes and cleans the audio after the last chunk, behind any chunk whose cleaning is still running; a slow choice can leave a backlog.
A dictation with no chunk is recognized and cleaned whole after the stop. That is one shorter than about 9 seconds, or one with no pause of a second after 8 seconds and under 25 seconds of audio pending.
If a mapping or a quotation spans two chunks, Conch cleans the whole text after the stop, because each chunk was protected alone.
A part that Basic cleanup leaves empty adds nothing to the result.
If cleaning any part fails, the whole result gets Basic cleanup and the status line gives the reason.

## Microphone and paste

Microphone in Settings starts at System default, which follows the input your system uses, including when you switch it.
Choose a device to always record from it. If it is unplugged, Settings says so and Conch records from the system input.
Audio input under General in Settings lists the devices when you open it, so open it again after plugging one in.
On macOS, Conch keeps the microphone open and paused between recordings, so a recording starts as you press the shortcut.
A Bluetooth headset is the exception: measured on Sony WH-1000XM4 headphones, its microphone sent only silence for 0.6 to 1.2 seconds after each recording started, so speech in that time is lost. The recording indicator shows when audio arrives. A wired or USB microphone started in about 0.1 seconds.
The system shows the microphone as in use only while you record, and for a moment when Conch opens it at launch, after you grant access, or after you change the Microphone setting.
If a kept microphone sends only silence for 2 seconds, Conch opens the microphone again during the recording. A kept stream may stop sending audio without an error, for example after the Mac sleeps or a headset reconnects. A recording that got only silence does not keep its microphone for the next one.
Automatic paste, under Options on the Dictation page, is on by default. Turn it off and Conch only copies each result; paste it yourself.
With Automatic paste off, Conch does not ask for the Accessibility permission.

## Repositories, mappings, and the shortcut

The sidebar switches between Dictation, Vocabulary, History, Computer use on a Mac, and Settings, and shows whether Conch is ready. In a narrow window it moves to the top. When the names no longer fit, point at an icon to see its name.
Dictation holds Dictate, Profiles, and Options. Vocabulary holds Mappings, Repositories, and Cleanup words. Settings holds what the whole app shares: General, with the microphone, permissions, and updates, and Logs.
Only the list, result, or settings on a page scroll; the heading, tabs, and buttons around them stay in view. In a window too short for both, the page scrolls too.
On Repositories, click Add repository to choose a folder, or Enter a path instead to type one.
Changes to repositories, mappings, and settings stay in a draft until you click Save changes in the bar that appears at the bottom.
A choice that applies at once, such as a repository under Context or Accept and always replace, leaves your unsaved changes in the draft, even when both change the same setting. An edit you make while a save runs stays unsaved.
Conch indexes a saved repository within a few seconds and indexes it again when its files change. Changes inside hidden folders such as `.git` and inside `node_modules`, `target`, `dist`, `build`, `vendor`, and `__pycache__` do not start a new index. Click Refresh indexes to index every repository now from every file; on macOS and Linux the automatic index reads only the files that changed.
Each repository shows Ready, Partial index, or Folder not found, its term count, when it was last indexed, and how many symbol extractions were skipped.
Click Terms to browse what Conch indexed for a repository: file paths, file names, and function, class, and type names.
Search the terms, filter them to Files or Symbols, and move through them 100 at a time with Previous and Next.
Click Exclusions to add ignore patterns, one per line.
The active profile's repositories supply context. Change them under Context on the Dictation page or on the Profiles tab.
Define global or repository mappings for recurring transcription errors on Mappings. Add mapping puts the cursor in the new row.
Each mapping has an enable switch, the spoken phrase, the replacement text, and a scope.
After you remove a repository, its mappings stay and show Removed repository as their scope. They apply nowhere until you choose another scope.
Conch sends the recognizer a short spelling hint. It includes replacements from enabled mappings, then identifiers and acronyms from the active profile's repositories.
With English selected, only compound identifiers such as `readFile` from mappings enter the hint. A hint can make the recognizer capitalize ordinary words or finish an incomplete sentence. All enabled mappings in scope still apply after recognition.
For English, Conch also leaves out the hint when the last tenth of a second is loud enough to suggest a cut during speech.
Spelled-letter matching, which turns "pod gee see" into `podGC`, uses English letter names and works for English only. In other languages and in Auto-detect, a recognizer that writes the capitals ("pod GC") still matches, and mapping and identifier matching ignore case for every script by Unicode simple case folding, the same rule the mapping patterns use. Sound-alike matching also reads the German sharp s (U+00DF) as `ss` and treats the Greek capital sigma (U+03A3), small sigma (U+03C3), and final sigma (U+03C2) as one letter. A combining mark stays with its letter. Conch does not normalize text, so a precomposed letter and a letter followed by a separate combining mark count as different spellings.
If a repository suggestion appears for a phrase you say often, choose Accept and always replace. Conch saves a mapping for that phrase and applies it from the next recording.
To skip the review step, turn on Auto-accept in a profile. Conch then replaces a heard phrase with the identifier it sounds like whenever the words match one indexed spelling, so the pasted text contains the symbol name. A phrase that matches several different spellings, overlaps another suggestion, or conflicts with mappings still waits for review. Each replacement is listed under Accepted edits with an Undo button; Undo changes the result in Conch only, so copy it again to replace text that was already pasted. Auto-accept is off by default, and a wrong match is possible because the matching is by sound.
The default shortcut is Command-or-Control + Shift + Space in push-to-talk mode.
Under Options on the Dictation page, click Change shortcut and press a key, such as F5, or a key combination.
Keys that type or edit text (letters, digits, punctuation, Space, Enter, Tab, and Backspace) need Command, Control, or Alt, because Conch takes the shortcut's key from every other app. So do Caps Lock, Num Lock, and the number pad's Enter and = keys. The other number pad keys work alone.
A modifier key alone, such as Right Option or Fn, cannot be the shortcut.
On a Mac keyboard, hold Fn with F1 to F12 unless "Use F1, F2, etc. keys as standard function keys" is on in System Settings.
Conch pauses its registered shortcut during capture and ignores repeat events.
Escape or leaving the control cancels capture.
The new shortcut works as soon as you release the keys, without Save changes.
The in-app recording buttons work independently of shortcut availability.

## Recording

Recordings stop after 180 seconds.
Conch starts the recognizer when recording starts and recognizes each finished chunk while you keep speaking.
A chunk ends at the first pause of one second after 8 seconds of audio, or at the quietest point once 25 seconds are pending.
Only the audio after the last chunk remains to be recognized when you stop.
With English selected, Conch checks where two parts meet. For example, if the first ends in "because." and the second starts with "We", Conch joins them as "because we". It also checks the parts after Enhanced cleanup. Other languages and Auto-detect keep the original joins.
If the recognizer inserts what looks like a speaker label with a name and dotted initials followed by a colon, Conch recognizes that audio once more with a different prompt. It uses the second reading only if it omits the label and agrees on the surrounding words. This check can add time when it runs.
If a chunk fails, Conch recognizes the whole recording once.
Logs in Settings records the time from the stop to the text and how long each stage took: capture, recognition, preparation, cleanup, and delivery. Cleanup is the wait for the tail's cleaning when chunks were cleaned during the recording; it appears only with Enhanced cleanup. With Managed S1-mini it also shows the time the model reported for its latest request, for example `cleanup 542 ms (model 290 ms)`, so a slow model shows apart from slow work around it. When recording starts, Conch sends the model one token so it is loaded before the first cleanup.
Workers stay running between recordings and stop after 10 minutes (recognizer) or 5 minutes (managed cleanup) without use.
Conch stops workers left by a crashed earlier run when it starts.

## Recording indicator

A small dark pill floats above other apps while you dictate.
Until the microphone sends its first audio, the bars are flat and grey and fade in and out together, and the time stays at 0:00; speech in that time is not recorded.
If a newly opened microphone still sends only silence after 6 seconds, the recording ends and the pill says the microphone sent no audio.
When audio arrives, the bars turn green and follow your voice, and the time starts.
While Conch prepares the result, the bars become circles that rise and fall as a wave, and the time dims. The pill then fades out, and the text does not wait for that.
When Conch pastes the result, the pill disappears without a message.
It shows text only when the result was copied but not pasted, when there was no text to copy, or when something failed.
With more than one profile, a person icon and the active profile's name follow the time while you record. Clicking them lists the profiles above the pill; click one to switch. The list closes when you choose a profile, click the name again, or stop.
With one profile, and while Conch prepares the result, the indicator ignores pointer input. It is built not to activate Conch when clicked, so the app you dictate into keeps its focused field; this is untested on an installed build.
It uses the monitor work area to stay above the Dock or taskbar, with 24 logical pixels of bottom clearance when space permits.
It refreshes its bounds while visible to follow work-area changes.
Floating indicator under Options on the Dictation page can turn it off.
Minimize Conch to leave it available while dictating in other apps.

## Background operation

Closing its main window hides it and removes the Dock icon on macOS.
Conch keeps running with its menu bar icon, global shortcut, and recording indicator.
The icon shows a dot while recording and an ellipsis while preparing text, and its menu has Show Conch, Profile when there is more than one profile, Check for Updates, the installed version, and Quit Conch. The menu bar shows the icon only.
The first menu item names the current state. On Windows the icon's tooltip names it too. On macOS the icon has no tooltip, because macOS can leave a changed tooltip on screen.
Clicking the Dock icon or choosing Show Conch brings the window back.
If the menu bar icon cannot be created, closing the window quits Conch instead.
Quit Conch cancels active work and stops the inference workers.

## Updates

Conch checks GitHub for a newer release shortly after launch and then every 24 hours.
When one exists, the menu bar item reads Update to X.Y.Z and General in Settings offers an Install button.
Installing downloads the release, waits for any recording to finish, stops the workers, installs, and restarts Conch.
General in Settings has a switch for the automatic check, and Check for updates there or in the menu bar item looks on demand.
macOS keys the Accessibility grant to the signing identity, so an update keeps it only when the release is signed with the same identity as the installed copy.
A copy you built yourself switches to the official build on its first update.
Only an AppImage updates itself on Linux.

## History

Conch keeps only the latest result unless you turn on Keep history on the History page and click Save changes. It is off by default.
With it on, Conch saves each delivered result with its raw transcript and the time, up to 500 entries; the oldest goes first.
Edits and accepted suggestions on the Dictation page update the saved text.
The History page lists entries newest first, 50 at a time. Search matches the result or the raw transcript.
Copy puts an entry's result on the clipboard, Copy raw puts the raw transcript there when it differs, and neither pastes.
Delete removes one entry. Clear history asks for confirmation and removes all of them.
Turning Keep history off stops saving but keeps what is already there until you delete it.
Entries are stored unencrypted in Conch's local database; see [privacy](privacy.md).

## Logs

Logs in Settings shows what Conch did and why, newest first, 50 entries at a time.
Each entry has a time, a level (Info, Warning, or Error), a source, and a message, and some have details behind a Details link.
The sources are `app`, `audio`, `cleanup`, `computer use`, `delivery`, `dictation`, `download`, `index`, `listening`, `permissions`, `recognizer`, `ui`, `update`, and `widget`.
Conch logs how long each recording waited for the microphone to start and for its first audio, a warning when a recording got only silence or Conch opened the microphone again because it sent none, an error when a newly opened microphone sent no audio, each dictation's stop-to-text time with its stages, how each result was delivered and why a clipboard fallback happened, cleanup and recognition failures, inference worker starts, stops with the reason, and failures with the recognizer's last diagnostic lines, errors that the Dictation page showed for a failed command (source `ui`, cut at 500 characters, with a repeat within a minute and more than 20 a minute dropped), model downloads, update checks, permission changes, and repository indexing.
The buttons above the list narrow it to warnings (warnings and errors) or to errors, and to one source. Search matches the message, the details, and the source.
Copy shown entries puts the entries on the page on the clipboard as text with UTC times, which suits a bug report.
For computer use, the log is meant to show what went wrong without asking you to repeat it:

- Each request has its stages in order. `queue` is before it began, `read` is reading a window with its number of elements and its app, `reply` is the wait for the assistant's next action, `read again` and `check` are looks at the window before an action or around a question, `question` is the wait for your answer, `pause` is while you typed or dictated, and `page` is a page that a link opened. Each action has its kind, such as `press`, what kind of element a press was for, and why an action did not happen. Stages that repeat share a line with the whole time of each, such as `40 times: reply 40 ms, read again 3600 ms, press 1600 ms`. The assistant, the load of the Mac, and the memory it swapped out come first.
- What it took to understand you: how long after your last word a request went off, the number and time of the recognitions, and the verdict of Jev. The source `listening` has each change of the listening and each wake word.
- The source `widget` has when the widget appeared or left and why, also in full screen.
- Calls that Cua Driver refused, with its code and what the refusal is about but not its words, calls that took a second or longer for, starts of the assistant, the reason of a failure, and your choices under Computer use when they change.

Show log file opens the file manager at `conch.log` in Conch's data directory.
Clear logs asks for confirmation and deletes every entry.
Conch writes the log whether or not Keep history is on, keeps about 4 MB (`conch.log` and the previous `conch.log.1`), and deletes the oldest entries first.
Logs never contain audio, transcripts, result text, or source text. They show your home directory as `~` and any other absolute path as `.../file name`; see [privacy](privacy.md).
The Dictation page links its status line and its error banner to the logs.
Each error banner and confirmation above a page has a Dismiss button. Dismissing a dictation error clears it until the next one.

## Delivery

Conch copies each initial nonempty result once.
While Automatic paste is on, Conch requests one paste when the same eligible text input remains focused across the delivery check.
With Automatic paste off, it only copies the result and the status line says so.
It never sends Enter.
Uncertain or secure fields receive clipboard fallback.
Review edits and accepted suggestions require explicit copying.
Keep original rejects a proposed edit, and Undo reverses an accepted edit when its replacement remains uniquely identifiable after manual editing.
The raw transcript remains available until another result replaces it or Conch closes.

## Computer use

On a Mac, Conch can also work in your apps. You speak or type a request, and an assistant reads the window in front, clicks, types, moves windows, points at things on the screen, and answers. It is off until you turn it on, and dictation never needs it.

### Setup

In the sidebar, choose Computer use and open Setup.

1. Under Connection, choose an assistant and its model. This choice is separate from Enhanced cleanup.
   - Claude Code, installed and signed in.
   - Codex, installed and signed in.
   - [Hermes](https://hermesagent.com/docs/user-guide/features/api-server), running on this Mac or on your network with its API server on. Enter its address. The key is `API_SERVER_KEY` in `~/.hermes/.env` on the server. Add `export HERMES_API_KEY=<key>` to your shell's startup file, such as `~/.zshrc`, and restart Conch. Conch never saves the key.
2. Under Mac access, install [Cua Driver](https://github.com/trycua/cua), a free app that reads windows and sends clicks and keys. Download gets version 0.76.3 (73 MB), checks its hash and its publisher's signature, and puts it in Applications. Conch uses a copy that is already there if its publisher signed it.
3. Grant Accessibility and Screen Recording to Cua Driver. Allow opens its guide to the two switches. The two belong to Cua Driver. System audio is for Conch itself and optional: with it, Conch hears you over a video when you [keep the mic open](#keep-mic-open).

Save a new assistant, then click Turn on computer use.

Your context, also under Setup, is a text about you and how you work, up to 4,000 characters, such as "I read mail in Gmail in Brave". The assistant gets it with every request.

### Speak or type

Press Command + Shift + K in any app. The widget opens and listens at once.

- Press and let go: Conch sends the request after 0.9 seconds of silence, or when you press the shortcut again. A sound that goes on, such as music or typing, ends it too once 0.9 seconds of it added no words.
- Hold: Conch listens until you let go, however long you pause.
- Press it again before you say anything to close the widget.

The microphone button in the widget's text field starts a spoken request too. To type instead, click the text field. Enter sends. Until you click there, your keys go to the app in front, and they do again after you send, press Esc, or click elsewhere in the widget.
Green waves show in the field while the microphone is on for you, and they follow your voice. A microphone that waits for a wake word shows none.
A red stop button takes the microphone's place while the microphone is on, a task runs, or Conch speaks. It ends all of that at once.
The widget stays open, and the next press of the shortcut or a wake word listens again. An answer clears after 30 seconds, and one in the widget not while you speak, type, or point at the widget. Clear answers under Controls changes the time, and Never keeps the answer.
The widget opens at the bottom right. Position under Controls offers nine places, and you can drag the widget anywhere.
Conch uses the microphone and the language of your dictation settings, and the recognition model of the active profile. While the chosen microphone is not connected, an open microphone is the one of macOS, and Conch turns to the chosen one as soon as that is there and sends sound.
The app in front stays in front, except while Conch presses keys, or types into an app that takes no text in the background, such as an Electron app: then the window comes forward for that moment.

A request can be "reply to Robin that 7:30 works", "pause the video", "put this next to my notes", or "where do I change the font?". The widget says where Conch works, and then shows the answer. Conch says nothing about what you can see happen, such as an app that opened or a message that went out. It answers questions, asks what it cannot tell, and says what did not work. A follow-up continues the same conversation, which Conch forgets after 10 minutes without a request.

Controls groups the other choices under Listening, Wake words, Answers, Widget, Actions, and Memory.

Quick actions, on by default, lets actions in a row follow each other without a wait. Cua Driver otherwise waits up to 0.3 seconds after each click, key, scroll, or drag for a window, menu, or dialog that it opens. Conch still waits for the last action before it reads the screen again, so it sees what that action opened. Some actions wait less: when the assistant repeats the same press of a slider or of a button for the volume, the zoom, or some seconds of a video, or the same arrow or page key, and the first one opened nothing, the ones from the third on do not wait. Conch still finds and checks the element before each one. This does not count for an action that needs your yes. Without Quick actions, Cua Driver waits after each of them. In Calculator, a click took about 340 ms with Quick actions and 680 ms without it.

### The size of the widget

Size under Controls chooses between two:

- Small, the default, is one line that says what goes on. It grows for an answer and for a question, and becomes one line again. Point at it for the close button. Drag it by the shell, where the pointer becomes a hand, or by any part but its buttons, also by the empty field, which a click without a move opens for typing.
- Full also lists each step and shows your words while you speak, in gray.

Hide in full screen, on by default, takes the widget off the screen while an app or a video fills it. The shortcut and the wake word still work there and bring the small widget, which leaves again when Conch is done. The answer shows on the screen without it. When you call it and nothing comes of that, it leaves 4 seconds later at the latest once Conch has stopped listening, unless you point at it or type. A question always brings it back.

### Keep mic open

With Keep mic open, the microphone stays on after you used the shortcut or the wake word, so you can go on talking. It turns off when you click the stop button in the widget, close the widget, or say "stop listening" or "close".
While a task runs or you speak, Esc and "stop" end only that and leave the microphone on.

The assistant gets what the microphone hears as overheard and ignores what is not for it. The widget then shows those words for seven seconds, so you can say it again when they were for Conch. Say the wake word first when you want no doubt.

Conch hears you over a video: it takes what the Mac plays out of the microphone, so neither a video nor Conch's own voice counts. The sound of your apps stays as it is, at its full volume. For this, Conch listens to what the Mac plays while the microphone stays open and something plays, and for three seconds after. macOS asks for System Audio Recording the first time, and System audio under Mac access in Setup shows whether you allowed it. It needs macOS 14.4 or later.
When you refused that access, the widget says "Conch also hears what your Mac plays." while the microphone is on for you and another app plays, and Controls says so under Keep mic open. Allow opens the place in System Settings. Not now hides the line in the widget until Conch starts again.
Without that access, the microphone also hears the video, so Conch can take words of it for yours, and Conch does not listen while it speaks. With it, you can talk over Conch once it has heard the Mac play for 1.5 seconds since the microphone opened. A video much louder than your voice at the microphone still makes words hard to recognize. The first second of sound after the microphone opens can get through, because Conch first has to learn how the room sounds.

Judge speech with Jev adds a second model that answers in about a tenth of a second. Jev decides which words are for Conch, so the others never reach the assistant, and it notices sooner that you have finished. Make a key at [TypeSafe](https://typesafe.ai), add `export JEV_API_KEY=<key>` to your shell's startup file, and restart Conch. Conch never saves the key. When Jev does not answer, Conch works as it does without it.

### Wake words

With Listen for a wake word, the microphone stays on while Conch runs, and the wake word opens the widget from anywhere. It is off by default.
Say the wake word and the request in one breath, or pause after the wake word.

Wake with chooses between two kinds, and only the chosen one runs. You can have up to eight of each:

- A phrase that you type, such as the default "Hey Jarvis". Conch compares what the smallest recognition model you installed for your language wrote with how the phrase sounds. Two or more words work best, and names that a recognizer knows work better than invented ones.
- An [openWakeWord](https://github.com/dscripka/openWakeWord#training-new-models) model in an `.onnx` file. Its project has a notebook that trains one for your own phrase. Add .onnx file copies it, after Conch downloaded the two models that every such file needs (2.4 MB). The name of the file becomes the name of the wake word. The ready-made models of that project do not allow commercial use.

With a file, no recognition model runs while Conch only waits for the wake word. One still runs while a task runs, while Conch asks for an approval, and while it is muted, so it can hear "stop", "no", and "unmute".

Sensitivity sets how closely what you say must match. Higher also reacts to other phrases more often.
Conch checks the start of each stretch of speech on this Mac and discards everything without a wake word. With an `.onnx` file it also discards what was said right before the wake word.
Conch refuses a file that answers to silence.

### Words for Conch itself

These work when they are all that you say, while the microphone is open, after the wake word, or with the shortcut:

- "Stop" ends the task or the spoken answer. While a task runs, it needs no wake word when one is on.
- "Mute" keeps Conch from sending anything until you say "unmute" or a wake word, press the shortcut, or click the microphone button. The microphone stays on to hear that. "Mute and stop" also ends the task.
- "Stop listening" turns off a microphone that was kept open. The wake word still works.
- "Close" closes the widget as well.
- "No" refuses an action that Conch asks about.

Inside a longer request, the assistant can do the first four for you too, such as "open my calendar and then close yourself".

### While you speak

This sets what Conch does before you have finished a sentence:

- Wait: nothing.
- Get ready: it starts the assistant, reads the window in front, and opens an app that you name. This is the default.
- Start working: Conch brings an app that you name to the front itself, as soon as it hears the name, and the assistant gets your words as you say them. It hears "open", "launch", "switch to", "go to", "go back to", "head to", "bring up", and "take me to", also after words such as "okay, so let's". The first words of a name are enough when the sentence goes on, as in "go to T3 and send a message". A first word with a digit, such as T3, is enough before any other word. It can open apps and pages, switch windows, follow links, select rows, open menus, scroll, and pause what plays. It presses buttons, types, sends, and asks only when you have finished. When the whole request goes on from the words it has, it finishes what it began and then goes on; when you said something else in the end, it starts again from your whole request. If you take the request back, what it opened stays open. It uses more of your assistant's limits.

Conch acts before the end only on words that are surely for it: those after the shortcut or a wake word, and with Keep mic open also those that Jev is sure about.
Hermes gets only whole requests, because Conch cannot stop the tools it has of its own. With Hermes, Start working does what Get ready does.

### Answers

Show answers decides where an answer appears:

- On the screen, the default: a short answer shows at the bottom of the window that it is about, like a subtitle. An answer of more than 240 characters, a failure, and a question show in the widget.
- In the widget: every answer shows there.

Answer size makes the answers on the screen Small, the default, Medium, or Large. An answer that has no room in its window at that size shows at the bottom of the screen. The notes beside drawings keep their size.

With Draw on the screen, Conch also draws on what it talks about and writes a note beside it, where there is room. It draws a loop around a button or a field, and in a picture, a chart, or a map it draws outlines of any shape and arrows by hand. Conch brings a covered window to the front to draw on it.

Clicks go through everything that Conch shows on the screen. A click or a scroll clears it, but an answer stays until you had the time to read it. It also goes after the time that Clear answers sets, and with the next request. Drawings and notes go when their window moves.

Speak answers is off by default. Conch then also says what it shows. The voices come from Supertonic 3, which runs on this Mac after a download of about 400 MB. It uses about 500 MB of memory while it speaks and for two minutes afterwards. Quality trades the wait before the first word for a better voice. The macOS voice needs no download, and Conch uses it until the other one is there.
Conch speaks the first 1,200 characters of an answer.

### Screenshots

Say "screenshot this window" or "screenshot the whole screen", and Conch copies the picture to the clipboard. Ask for a file too, and it goes where macOS puts your screenshots, which is the desktop unless you chose another folder.
The windows of Conch and its answers are never in it. Drawings and their notes are there when you ask for them, such as "circle the Export button and screenshot it with the circle".
The whole screen means the main one. Conch takes no picture of a blocked app, and none of the whole screen while a blocked app shows on it. It asks first where every action does, and when your own words do not ask for a screenshot or for a file.

### Volume

Say "turn it down", "set the volume to 30", or "mute the sound", and Conch changes the sound of the output that macOS uses. Some displays and speakers can only be changed on the device, and Conch says so. "Mute" alone is for Conch itself.

### Camera

Conch has no camera of its own. To show it yourself or something you hold, ask it to open Photo Booth, then ask what it sees. It looks at the Photo Booth window like at any other window, and you see the same picture there.

### Memory

With Remember things, off by default, Conch keeps what you ask it to remember, such as "remember that I take the 9:10", and the assistant gets it with every later request. The widget shows what it remembered, with Undo.
Conch remembers something only when your own words ask for it, and it asks you before it keeps words that you did not say, or leaves out one that changes their meaning, such as "not" or "only". It knows that wording in English, German, French, Spanish, Italian, Portuguese, and Dutch.
Memory under Controls lists up to 50 things of 200 characters each. You can add and remove them there.

### Interrupt a task

Speak or start typing to pause a task. Send the new request to redirect the task, or delete the text to let the task go on.
Use the mouse in the app that Conch works in, and the task pauses too. It goes on when the mouse has rested there for two seconds. The mouse in another app holds up nothing.
After a pause, Conch drops the action that was about to run and looks at the window again.
Press Esc in any app, or click the stop button, to end a task, a spoken answer, or a request that you are speaking. What Conch did before the stop stays. Other apps do not receive Esc at those times. A task does not start when another app has taken Esc as its shortcut.
A task waits while you dictate, and Conch listens to nothing else then.

### Approvals

Conch asks before an action that sends, deletes, pays, or confirms, and before it presses Return outside a search field or a text editor. It also asks before it opens an address that could carry data. A web search, the start page of any site, and an address that you said open without a question. So does a page of a well-known site, such as Netflix or YouTube, unless the address can do more than show a page, such as download a file. It finds sensitive actions by the words on the button in English and some words in German, French, Spanish, Italian, Portuguese, and Dutch, by asking the assistant to mark them, and by asking about every button it cannot read. A button whose effect its label does not tell can still be pressed without a question, so restrict the apps where that matters.
The question shows the action, the app and window, the filled-in fields, and why Conch asks. Scroll inside the fields to read long text. Allow once allows that one action. Do not allow, or a spoken no, ends the task.
Approve with, under Permissions, decides whether a spoken yes counts. Click only is the default, because anyone in the room can say yes. The second choice needs a yes with what to do, such as "yes, approve it" or "yes, send it", and the third takes a plain "yes". "Approve it" needs no yes, and "yes, approval", which recognizers often write for it, counts too. Talk about an approval, such as "I approved it" or "can you approve this?", never does, and neither does a yes with any other word in it, such as "yes, don't". When Conch could not make it out, the widget shows what it heard and goes on asking. With the last two, the microphone turns on while Conch asks, and it counts only what is said after the question appears, after a short silence, and while Conch itself does not speak. Without that silence, "approve it" could be the end of "don't approve it". A "no" always counts. "Mute", "stop listening", and "close" turn that microphone off. Nothing counts while Conch is muted or after you closed the widget. If you start to type or dictate before you answer, or the window changes in a way that matters, the action is not done. A running clock, the position of a player, and new lines in a chat do not matter. Another title, a changed field, a new dialog, or a changed button does. The question says so when Conch could read only a part of the window.
A long window, such as a page with many videos, is read up to 600 elements, so an open menu at its end can be missing. Conch then finds the item by its words. A question about it also reads the window up to that limit, and both readings must stay the same until the yes.
Dragging something onto a button that sends or onto the Trash asks too, and so does dropping it where Conch cannot read what is there. Moving, resizing, and minimizing a window, and opening a menu with the right button, ask only in apps where every action does. The question says where the window goes.
Conch acts only on what an app lists for accessibility. It cannot click a spot that it sees only in a picture, but it can drop something there.
A hidden widget comes back when Conch has a question, or an answer that is not on the screen.

Ask before, under Permissions, sets what Conch asks about:

- Sending, deleting, paying asks before the actions above. Any app starts with this.
- Every action asks before each click, key, and typed text. Terminals, code editors, and System Settings start with this, because any input there can run a command.
- Blocked keeps Conch from reading or using the app.
- Nothing never asks, so Conch also sends, deletes, and pays there. You can choose it only for one app at a time.

Add app gives one app a choice of its own, looser or stricter than the others. It covers the whole app, so a website in a browser has the browser's choice, and so has an address that Conch opens there. A choice also covers versions of the app, such as "T3 Code (Beta)" for "T3 Code".
T3 Code, Claude, and Codex ask like any app, and also before a button that lets their assistant go on, such as Run, Continue, or Always allow.
Password managers are always blocked. So is Conch, so the assistant cannot change its own settings. Conch never types in a password field.
Play and pause go to the app that macOS chooses, so the rules of every app that plays sound count for them. When nothing plays and any app has a stricter rule, Conch uses the player's own button instead.

### Hermes

Hermes keeps its own tools, such as search, research, and smart home control. They run on its server. Conch shows their names while they run and passes on the approvals that Hermes asks for. Conch cannot check what they do, and the rules under Permissions cover only this Mac.

See [permissions](permissions.md) for what paste needs and [privacy](privacy.md) for what leaves the device.

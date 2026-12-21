# Cleanup and privacy

Basic with no hesitation tokens keeps recognition output after exact mappings.
Basic with tokens removes configured standalone hesitation tokens and preserves quoted text, excluded terms, mapping output, and exact repository vocabulary.
Repository corrections remain suggestions until accepted.
Enhanced uses managed local S1-mini, an assistant you installed (Claude Code or Codex), or a chat-completions endpoint on this device.
It masks protected spans and checks placeholder order, selected constraint terms, and numeric literals.
These checks cannot prove semantic equivalence.
Errors, timeouts, oversized inputs, and failed preservation checks deliver the Basic result.
Conch does not send a later cleanup response after fallback or cancellation.

Enhanced cleanup starts disabled.
Claude Code sends the transcript to Anthropic and Codex sends it to OpenAI, under your own account with that provider. The profile says so before you save the choice.
Only the masked transcript and a fixed cleanup instruction leave Conch. Codex adds its own instructions and your global `AGENTS.md`.
The transcript can still contain confidential information, and each request counts toward your account's usage.
Conch runs the assistant without a saved session. Claude Code gets no tools; Codex gets no shell and a read-only sandbox.
Conch stores no API keys and does not read the assistant's credentials.
A local endpoint must be on this device.
Conch never falls back from a local choice to an assistant.

Computer use is off by default, and nothing reads a window until you turn it on and send or start to speak a request.
While a request runs, Conch sends the assistant your request, the local time, the text of the window it works in, the titles of up to 12 other open windows, and, when the text is not enough, a picture of that window. Claude Code sends them to Anthropic and Codex sends them to OpenAI, under your account. Hermes receives them on your server and sends them to the model that you set up there.
The assistant also gets the text that you wrote under Your context and, with Remember things, the list under Memory. Both are kept with the settings on this Mac.
With Get ready, Conch reads the window in front while you still speak, and sends nothing before the request is whole. With Start working, it sends your words and the window to Claude Code or Codex several times while you speak.
Window text can contain confidential information. Block the apps that Conch must not read under Permissions on the Computer use page. Their windows and titles are left out.
Claude Code and Codex get no tools. They answer with actions, and Conch decides which of them need your yes. Codex still reads your global `AGENTS.md`.
Hermes keeps its own tools, which run on its server. Conch cannot check them. Conch sends the key and your requests to the address you enter, without redirects, and refuses an address outside your network that does not use https. It never saves the key.
Text in a window can try to give the assistant instructions. Conch marks window text as content and asks before sensitive actions and before it opens an address that could carry data, but neither is a guarantee.
Speech to computer use is recognized on this Mac, kept in memory, and discarded. With Listen for a wake word the microphone stays on while Conch runs, and with Keep mic open until you close the widget. macOS shows its orange dot then. Before a wake word, Conch keeps at most a few seconds of speech and sends none of it anywhere. A phrase that you typed can begin up to two words into what you say, and those words can be sent with the request when the recognizer spells the phrase differently the second time.
To hear you over a video, Conch listens to what the Mac plays while such a microphone is open and something plays, if you allow System Audio Recording. It uses that sound only to take it out of the microphone, keeps at most three seconds of it in memory, and neither recognizes, saves, nor sends it.
While the mic is kept open, the text of everything that it hears goes to the assistant, because the assistant decides what is meant for it. Muted speech goes nowhere.
Judge speech with Jev is off by default. It sends the text of what you say to Conch, of what a kept-open mic hears, and of your last request to TypeSafe. What Jev judges as not meant for Conch does not reach the assistant. Your last request is forgotten with the conversation, after 10 minutes or when you turn computer use off.
Conch downloads two models of openWakeWord from GitHub when you add your first `.onnx` file. The file stays on this Mac.
Spoken answers are made on this Mac. Conch downloads the voice from Hugging Face only when you click Download.
A screenshot that you ask for goes to the clipboard, and into a file only when you ask for one. The assistant does not get that picture.
Conch saves no request, window text, or answer, no other picture, and its log holds nothing of them: only times, counts, the kinds of actions with the reason when one did not happen, the names of the apps that Conch read, your choices under Computer use without your own words, and how each request ended, with the kind of an error that the assistant reported.
Cua Driver runs on this Mac. Conch starts it with its usage reports turned off and downloads it from GitHub only when you click Download.

Conch asks GitHub for the newest release's manifest shortly after launch and then every 24 hours.
The request carries no transcript, audio, setting, or identifier, and GitHub sees the device's IP address.
General in Settings turns the automatic check off, and the manual check stays available.
Conch installs an update only when you choose to, and only after verifying its signature against the public key built into the app.

Settings and vocabulary indexes use a local SQLite database.
Repository files supply paths and declared symbols without executing repository code.
Conch keeps audio and the latest result in memory.
Conch discards audio after success or cancellation.
Failed recognition retains bounded audio in memory for Retry until another recording, cancellation, or exit.
Conch writes no audio files.
Conch writes no transcript history unless you turn on Keep history on the History page, which is off by default.
With it on, Conch saves each delivered result and its raw transcript, with the delivery time, in the same local database, and keeps the newest 500.
The History page copies, searches, and deletes entries, and Clear history deletes all of them.
Turning Keep history off stops saving but leaves existing entries until you delete them.
Transcripts can contain confidential information, and the database file is not encrypted.
Conch keeps a diagnostic log, `conch.log`, in the same directory, whether or not Keep history is on. It holds about 4 MB of timestamped entries: stage times, delivery outcomes, failures, worker starts and exits, downloads, update checks, permission changes, and repository index sizes.
Entries never contain audio, transcripts, result text, or source text. They show your home directory as `~` and any other absolute path as `.../file name`; an unquoted path that contains a space may leave a directory name behind.
When the recognizer fails to start or exits unexpectedly, Conch saves its last 20 lines that begin with a library prefix (`ggml_`, `whisper_init`, `whisper_model_load`, `error:`, and a few others) and drops the rest, because a worker can print the text it processes. Conch never saves the cleanup worker's output.
Logs in Settings copies, searches, and deletes entries, and Clear logs deletes all of them. The file is not encrypted.
Inference workers use authenticated loopback HTTP.
They stay running between recordings, stop after an idle period or on exit, and cancellation stops the ones the cancelled recording used.

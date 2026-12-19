# Conch agent guide

Conch is a cross-platform desktop dictation app built with Tauri 2, React/TypeScript, and Rust.
Read `README.md` and `docs/usage.md` for behavior and `GLOSSARY.md` for terms.
Use the glossary's terms verbatim and update `docs/usage.md` and the glossary when a decision changes.

## Layout

- `src/`: React interface with Vitest component tests beside each file. `App.tsx` holds the sidebar, the draft settings, and the save bar. `Dictation.tsx` with its tabs `Profiles.tsx` and `DictationOptions.tsx`, `Vocabulary.tsx` (`Mappings.tsx`, `Repositories.tsx`, `Terms.tsx`), `History.tsx`, and `SettingsPage.tsx` (`Logs.tsx`) are the pages. A setting that only dictation uses goes in `DictationOptions.tsx`, and one for the whole app in `SettingsPage.tsx`. In `ui.tsx`, `Scroll` wraps the part of a page that scrolls and `Group` gives related settings a heading and an accessible name. `types.ts` has `activeProfile`, `withProfile`, and `withRepositories` for changing a draft. `useSettings.ts` holds the view and the draft. `save_settings` writes every setting and refuses a write made from settings that changed meanwhile, so call it only through `change` or `save` there. `rebase` in `draft.ts` applies a change of the saved settings to the draft and keeps its unsaved edits. `Setup.tsx` and `PasteAccess.tsx` are the setup checklist, `RecordingIndicator.tsx` the floating indicator, `Bars.tsx` the bars that it shows for the voice, `style.css` the light and dark themes.
- `src-tauri/src/app.rs`: Tauri commands, shared state, the recording flow, and `process` (recognition result to delivery).
- `src-tauri/src/log.rs`: the diagnostic log (`conch.log`). `log::init` runs in `setup`; `log::info`, `warn`, `error`, and `record` are no-ops before it, so unit tests of other modules write no file. Never pass transcript, result, or source text to it. `timing.rs` times the stop-to-text stages for the log.
- `src-tauri/src/inference.rs`: model catalog (`Model` with engine and languages; `catalog` feeds `view`), worker pool (`acquire`, `preload`, `reap_idle_within`, `shutdown`, `reap_orphans`), recognizer and cleanup requests, model downloads. `languages.rs`: the recognition language table. `assistant.rs`: finds and runs Claude Code or Codex for cleanup.
- `src-tauri/src/chunk.rs`: splits a growing recording at pauses. `pipeline.rs`: recognizes chunks on a background thread; its `Switcher` recognizes the kept audio again after a profile switch. `audio.rs`: microphone capture and WAV encoding; `Microphone` keeps the input stream open and paused between recordings on macOS.
- `src-tauri/src/core.rs`: mappings, masking, Basic cleanup, suggestions, recognition hint, result edits. `Terms` holds a snapshot's indexed terms with the lookup tables derived from them; clones share both, and `storage::TermsCache` shares them between recordings. `spoken.rs`: sound-alike matching of identifiers against recognizer output. `fold.rs`: the case folding and word characters that mapping and identifier matching share. `index.rs`, `storage.rs`: repository vocabulary (`scan_with` reads only changed files through a `ScanCache`), settings with their profiles (`Profile`, `Settings::active`, `normalize`), and SQLite. `watch.rs`: when the background loop re-indexes repositories. `lock.rs`: `Locked::locked`, which locks a mutex even after a panic poisoned it; use it in place of `lock().unwrap()`.
- `src-tauri/src/platform.rs`, `macos.m`, `windows.rs`: focused-field detection, paste, permissions. `delivery.rs`: the copy-then-paste decision. `wake.rs`: which accessibility attribute wakes the target app, and turning it off after the recording.
- `src-tauri/src/update.rs`: update check, install, and restart with `tauri-plugin-updater`. `scripts/check-version.mjs`, `scripts/verify-signing.sh`, and `.github/workflows/release.yml` publish releases. `scripts/install.sh` is the one-line installer; it finds assets by name (`Conch_aarch64.app.tar.gz`, `*_amd64.AppImage`), so renaming them breaks it.
- `src-tauri/src/tray.rs`: menu bar icon, state display, show and hide of the main window. `indicator.rs`: floating recording indicator.
- `scripts/`: runtime build (`build-runtimes.py`), brand assets, `setup-local-signing.sh`, `bundle-local.sh`, `measure-auto-detect.py` (language detection measurements with its `auto-detect-samples.json`).

## Commands

```sh
npm ci
python3 scripts/build-runtimes.py   # builds src-tauri/workers; needs CMake and a C++ toolchain
npm test && npm run lint && npm run check
cargo fmt --manifest-path src-tauri/Cargo.toml --check
cargo clippy --manifest-path src-tauri/Cargo.toml --all-targets -- -D warnings
cargo test --manifest-path src-tauri/Cargo.toml
npm run bundle:local -- --install   # macOS: build, verify signing, replace /Applications/Conch.app
npx titer check --json              # do the changed tests test the change? see .claude/skills/titer
```

Acceptance tests marked `#[ignore]` need `.runtime/` (models, `ggml-silero-v5.1.2.bin`, and a synthetic WAV) and built workers: `cargo test --test acceptance -- --ignored`.
`src-tauri/examples/latency.rs` measures stop-to-text latency on real workers. `src-tauri/examples/dictation_check.rs` measures word errors, extra and missing capitals and stop-to-text time through Basic cleanup on a warm worker. On macOS, `uv run scripts/dictation-samples.py .runtime/dictations` writes synthetic clips with pauses, abrupt cuts, quiet speech and noise. Run `cargo run --manifest-path src-tauri/Cargo.toml --example dictation_check -- src-tauri/workers <model> .runtime/dictations`. It excludes the microphone and delivery. `src-tauri/examples/cleanup_latency.rs` measures the wait for Enhanced cleanup after the stop. `src-tauri/examples/context_latency.rs` times indexing and result preparation on real repositories. `src-tauri/examples/microphone_start.rs` times how long a recording waits for the microphone, opened and kept.

## Conventions

- Use `uv` for Python tooling, never plain `pip`.
- Ignore backward compatibility unless asked.
- Fix every lint error, test failure, and flaky test you encounter, including unrelated ones.
- Write tests first for behavior changes and record the failing run.
- Do not comment on PRs unless asked.
- Write prose in ASCII. Report only what was run. Separate tested macOS behavior from untested Windows and Linux support.

## Pitfalls

- **Signing and Accessibility.** macOS keys the Accessibility grant to the code signature. Plain `tauri build` signs ad-hoc, so every rebuild loses the grant. Install local builds with `bundle:local`, which signs with the "Conch Local Signing" identity and fails if the requirement is not `identifier "app.conch.desktop" and certificate leaf = H"<hash>"`.
- **CI signing.** Tauri's `APPLE_CERTIFICATE` import accepts only certificates named like Apple's (`Developer ID Application:`), so it fails on "Conch Local Signing" with `failed to resolve signing identity`. `release.yml` imports the certificate with `scripts/import-signing-certificate.sh` and passes only the identity hash in `APPLE_SIGNING_IDENTITY`, as `bundle-local.sh` does with `--config`. A `TAURI_CONFIG` environment variable does not override `signingIdentity`, and the build then signs ad-hoc.
- **Bundle resources.** `tauri.conf.json` lists only `licenses/*`, so `cargo test` and titer build without `src-tauri/workers`. Every bundle build passes `--config src-tauri/tauri.bundle.conf.json`, which adds `workers/*`; a bundle built without it ships no workers. Debug builds load workers from `src-tauri/workers` directly.
- **Updater artifacts.** `createUpdaterArtifacts` is on, so a bundle build without `TAURI_SIGNING_PRIVATE_KEY` fails after it finishes. Local and check builds pass `--config '{"bundle":{"createUpdaterArtifacts":false}}'`. The updater private key and password never go in the repository.
- **Restart.** `app.restart()` exits without the exit event, so `update::install_now` stops the workers itself before calling it.
- **Electron and Chromium apps.** They expose no accessibility tree until an assistive client asks. Electron honors `AXManualAccessibility`; Chromium browsers ignore it and honor only `AXEnhancedUserInterface`, after a 2 s delay. `wake.rs` picks the attribute (Electron is detected by `Electron Framework.framework` in the bundle) and turns `AXEnhancedUserInterface` off again when the recording ends. `platform.rs` gets the frontmost pid from `NSWorkspace` and wakes that app, because the system-wide focused-application query fails before the wake.
- **Hidden indicator webview.** By default WebKit may suspend a webview that stays hidden for minutes, and the first recording after a break then showed a solid grey indicator until the page repainted. `indicator::setup` turns background throttling off (macOS 14 and later); keep it off.
- **Agent shells have no Accessibility trust.** Focus detection and paste cannot be probed from an agent session, and a binary signed with Conch's identity does not inherit the grant when run from there. Ask the user to test the installed build. The status line under the result box names the reason for a clipboard fallback. Logs in Settings holds the stage timing and the details.
- **Workers.** `whisper-server` needs `CONCH_WORKER_TOKEN` and bearer authentication when run by hand. Metal and loopback servers fail inside a restrictive sandbox. Workers are pooled per process: tests must scope `shutdown` and `reap_idle_within` to their own temp directory, or parallel tests kill each other's workers. A test process that exits without `shutdown` leaks workers (the llama worker holds about 1 GB).
- **The app lock.** Synchronous commands run on the main thread and the indicator thread polls, all through `AppState::inner`. Do not hold it across a database write of an index, a delivery, or anything that waits on another app: `store_index` and `deliver_result` release it first. Lock order is `INDEX_WRITES`, `inner`, `indexes`, `terms`.
- **Preparation results.** `src-tauri/tests/fixtures/preparation.txt` pins what `core::prepare` returns for a varied vocabulary. Rewrite it with `CONCH_WRITE_GOLDEN=1` only for an intended change, and read the diff.
- **Recognizer output.** whisper puts each segment on its own line. `flatten_segments` joins them with spaces at the recognizer boundary. A possible speaker label needs a second reading of the audio before Conch can drop it. Keep empty cleaned parts aligned with their raw parts until `finish_for` joins them with the final profile. Keep the original samples for Retry and encode the whole recording only on failure.
- **Cancellation.** `Worker` is per recording and records the servers it uses. `stop` kills those servers; the pool respawns on the next request.
- **Disk.** A release Tauri build needs several GB. Do not clone a `target/` directory; set `CARGO_TARGET_DIR` to an existing cache.
- **Worker tests** that use a fake server need `python3` on Unix and are skipped on Windows.
- **Assistants.** Codex carried out a dictated request ("write me a haiku") until the transcript was marked as text to clean. After changing the prompt or a model in `assistant.rs`, try request-like dictations on the real commands; the tests use fake ones.

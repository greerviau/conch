use crate::lock::Locked;
use crate::shortcuts::Use;
use crate::{
    assistant, audio,
    chunk::Chunker,
    core::{self, ResultText, Snapshot},
    delivery::{self, Desktop},
    history, index,
    inference::{self, Kind, Worker},
    log,
    pipeline::{self, Transcriber},
    platform,
    session::{Phase, Session},
    storage::{self, Settings},
    timing::Stopwatch,
};
use serde::Serialize;
use std::{
    collections::HashMap,
    path::PathBuf,
    sync::{Arc, LazyLock, Mutex, atomic::AtomicU32, mpsc},
    time::{Duration, Instant},
};
use tauri::{AppHandle, Emitter, Manager, State};
use tauri_plugin_global_shortcut::{GlobalShortcutExt, Shortcut, ShortcutState};

pub struct AppState {
    pub data: PathBuf,
    pub workers: PathBuf,
    pub inner: Mutex<Inner>,
    /// The stored vocabulary indexes, so a recording starts without reading the
    /// database. Lock it after `inner` when holding both.
    pub indexes: Mutex<storage::Indexes>,
    /// The terms the latest recording used, for the next one that uses the same
    /// indexes. Lock it after `indexes`.
    pub terms: Mutex<storage::TermsCache>,
    /// The input, kept open and paused between recordings so one starts at once.
    pub microphone: audio::Microphone,
}
pub struct Inner {
    pub settings: Settings,
    pub session: Session,
    pub result: Option<ResultText>,
    /// The history entry that holds `result`, when it was saved.
    pub history_id: Option<i64>,
    pub error: String,
    pub stop: Option<mpsc::Sender<bool>>,
    pub worker: Worker,
    pub retry: Option<(Arc<audio::Captured>, Snapshot)>,
    pub downloading: bool,
    pub capturing_shortcut: bool,
    /// The shortcuts that wait while the user presses a new one.
    pub paused_shortcuts: Vec<Shortcut>,
    pub audio_ready: bool,
    pub level: Arc<AtomicU32>,
    pub recording_since: Option<Instant>,
    /// When the recording ended, for timing the wait for the result.
    pub stopped: Option<Instant>,
    pub recorded_seconds: u64,
    pub indicator_notice: Option<(Instant, String)>,
    /// The last Accessibility and microphone readings, so a change is logged once.
    pub permissions: Option<(bool, String)>,
    /// The recording in progress, while it is recording.
    pub live: Option<Live>,
    /// Whether the recording indicator lists the profiles.
    pub indicator_menu: bool,
}
impl Inner {
    pub fn new(settings: Settings) -> Self {
        Self {
            settings,
            session: Session::default(),
            result: None,
            history_id: None,
            error: String::new(),
            stop: None,
            worker: inference::new_worker(),
            retry: None,
            downloading: false,
            capturing_shortcut: false,
            paused_shortcuts: vec![],
            audio_ready: false,
            level: Arc::new(AtomicU32::new(0)),
            recording_since: None,
            stopped: None,
            recorded_seconds: 0,
            indicator_notice: None,
            permissions: None,
            live: None,
            indicator_menu: false,
        }
    }
}
/// The recording in progress: the snapshot it uses now and the way to switch it
/// to another profile.
pub struct Live {
    pub snapshot: Snapshot,
    pub switcher: pipeline::Switcher,
}
#[derive(Serialize)]
pub struct View {
    settings: Settings,
    phase: Phase,
    result: Option<ResultText>,
    error: String,
    indexes: Vec<(String, storage::IndexStatus, i64)>,
    history_revision: i64,
    logs_revision: u64,
    models: Vec<inference::ModelView>,
    assistants: Vec<assistant::AssistantView>,
    /// The models Claude Code cleanup offers, the default first.
    claude_models: &'static [assistant::AssistantModel],
    languages: &'static [crate::languages::Language],
    accessibility: bool,
    installation_path: Option<String>,
    platform: String,
    downloading: bool,
    microphone: String,
    can_retry: bool,
    shortcuts_available: bool,
    version: &'static str,
    update: crate::update::Status,
}
#[tauri::command]
pub fn view(app: AppHandle, state: State<'_, AppState>) -> Result<View, String> {
    // The interface polls this command. Read the database and ask the system
    // for permissions before taking the lock that recording and delivery need.
    let indexes = storage::index_status(&state.data)?;
    let history_revision = history::revision(&state.data)?;
    let accessibility = platform::permission();
    let microphone: String = platform::microphone_status().into();
    let assistants = assistant::view();
    let mut inner = state.inner.locked();
    let permissions = (accessibility, microphone.clone());
    if inner.permissions.as_ref() != Some(&permissions) {
        for (level, message) in permission_changes(inner.permissions.as_ref(), &permissions) {
            log::record(level, "permissions", &message, None);
        }
        if microphone_granted(inner.permissions.as_ref(), &permissions) {
            prepare_microphone(&app, inner.settings.microphone.clone());
        }
        inner.permissions = Some(permissions);
    }
    Ok(View {
        settings: inner.settings.clone(),
        phase: inner.session.phase.clone(),
        result: inner.result.clone(),
        error: inner.error.clone(),
        indexes,
        history_revision,
        logs_revision: log::get().map_or(0, |log| log.revision()),
        models: inference::catalog(&state.data),
        assistants,
        claude_models: &assistant::CLAUDE_MODELS,
        languages: &crate::languages::LANGUAGES,
        accessibility,
        installation_path: platform::installation_path(),
        platform: std::env::consts::OS.into(),
        downloading: inner.downloading,
        microphone,
        can_retry: inner.retry.is_some(),
        shortcuts_available: app
            .try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>()
            .is_some(),
        version: env!("CARGO_PKG_VERSION"),
        update: app.state::<crate::update::Tracker>().status(),
    })
}
/// Whether every enumerated setting holds a value Conch offers.
fn choices_valid(settings: &Settings) -> bool {
    matches!(settings.activation.as_str(), "push" | "toggle")
        && !settings.profiles.is_empty()
        && settings.profiles.iter().all(profile_valid)
}
fn profile_valid(profile: &storage::Profile) -> bool {
    !profile.name.trim().is_empty()
        && storage::ENHANCED.contains(&profile.enhanced.as_str())
        && inference::recognizer(&profile.recognizer)
            .is_some_and(|model| model.offered(&profile.language))
}
/// Whether Enhanced cleanup runs on each chunk during the recording. Managed S1-mini supports
/// English only, so other languages and Auto-detect use Basic, and the final result reports why.
fn chunk_cleaning(enhanced: &str, language: &str) -> bool {
    enhanced != "disabled"
        && (enhanced != "managed" || inference::managed_cleanup_supported(language))
}
/// Local Enhanced cleanup needs an endpoint on this device, and Claude Code cleanup needs one
/// of the offered models.
fn check_enhanced(enhanced: &str, cleanup: &crate::core::Cleanup) -> Result<(), String> {
    if enhanced == "claude"
        && !assistant::CLAUDE_MODELS
            .iter()
            .any(|m| m.id == cleanup.claude_model)
    {
        return Err("Choose a Claude model for Claude Code cleanup".into());
    }
    if enhanced == "local" && !inference::endpoint_allowed(&cleanup.endpoint) {
        return Err("Local cleanup needs an endpoint on this device, such as http://127.0.0.1:8080/v1/chat/completions".into());
    }
    Ok(())
}
#[tauri::command]
pub fn save_settings(
    app: AppHandle,
    state: State<'_, AppState>,
    before: Settings,
    settings: Settings,
) -> Result<(), String> {
    let shortcuts = app
        .try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>()
        .is_some();
    let old = store_settings(&state, &before, settings, |old, new, save| {
        if shortcuts {
            let registry = &mut crate::shortcuts::NativeRegistry(&app);
            return crate::shortcuts::replace(registry, &old.hotkey, &new.hotkey, save);
        }
        if new.hotkey != old.hotkey {
            return Err(
                "Global shortcuts are unavailable on this desktop; use the recording controls"
                    .into(),
            );
        }
        save()
    })?;
    let settings = state.inner.locked().settings.clone();
    if settings.microphone != old.microphone {
        prepare_microphone(&app, settings.microphone.clone());
    }
    crate::computer::configured(&app);
    let models = |settings: &Settings| {
        let mut ids: Vec<_> = settings
            .profiles
            .iter()
            .map(|p| p.recognizer.clone())
            .collect();
        ids.sort();
        ids.dedup();
        ids
    };
    if models(&old) != models(&settings) {
        // The old recognizer would idle for ten minutes holding its model in memory.
        inference::reap_idle_within(&state.workers, Duration::ZERO, inference::LLAMA_IDLE);
    }
    Ok(())
}
/// Checks and stores settings that the window made from `before`, and returns the ones they
/// replace. `register` gets the old and the new settings, moves the shortcut between them, and
/// calls its last argument to write the file.
///
/// It refuses settings made from ones that are no longer stored, because they would undo a
/// change made meanwhile, such as a profile switch in the menu bar. `useSettings.ts` knows that
/// message and starts again from the stored settings.
fn store_settings(
    state: &AppState,
    before: &Settings,
    mut settings: Settings,
    register: impl FnOnce(
        &Settings,
        &Settings,
        &mut dyn FnMut() -> Result<(), String>,
    ) -> Result<(), String>,
) -> Result<Settings, String> {
    let _writing = INDEX_WRITES.locked();
    let mut inner = state.inner.locked();
    if *before != inner.settings {
        return Err("The settings changed during the save. Save again.".into());
    }
    if inner.session.phase != Phase::Idle {
        return Err("Finish or cancel before saving settings".into());
    }
    if inner.capturing_shortcut {
        return Err("Finish choosing a shortcut before saving".into());
    }
    if !choices_valid(&settings) {
        return Err("Invalid settings".into());
    }
    for profile in &mut settings.profiles {
        check_enhanced(&profile.enhanced, &settings.cleanup)?;
        if profile.id.is_empty() {
            profile.id = uuid::Uuid::new_v4().to_string();
        }
    }
    for repository in &mut settings.repositories {
        if !repository.root.is_absolute() {
            return Err("Repository roots must be absolute paths".into());
        }
        if repository.id.is_empty() {
            repository.id = uuid::Uuid::new_v4().to_string();
        }
    }
    // Only the commands of computer use change these two.
    settings.computer_use.enabled = inner.settings.computer_use.enabled;
    settings
        .computer_use
        .shortcut
        .clone_from(&inner.settings.computer_use.shortcut);
    storage::normalize(&mut settings);
    crate::shortcuts::check_distinct(&settings)?;
    register(&inner.settings, &settings, &mut || {
        storage::save(&state.data, &settings)
    })?;
    state
        .indexes
        .locked()
        .retain(|id, _| settings.repositories.iter().any(|r| &r.id == id));
    Ok(std::mem::replace(&mut inner.settings, settings))
}
/// One page of a repository's indexed terms for the repository list.
#[tauri::command]
pub async fn index_terms(
    app: AppHandle,
    repository: String,
    query: String,
    kind: storage::TermKind,
    offset: usize,
    limit: usize,
) -> Result<storage::TermPage, String> {
    // The index held in memory is the stored one, so the page needs no read of the database.
    let index = app
        .state::<AppState>()
        .indexes
        .locked()
        .get(&repository)
        .cloned();
    tauri::async_runtime::spawn_blocking(move || {
        storage::index_terms(index.as_deref(), &query, kind, offset, limit.min(500))
    })
    .await
    .map_err(|_| "Index worker failed".into())
}
/// Indexes every repository again from the files on disk, for the Refresh button.
#[tauri::command]
pub async fn refresh(app: AppHandle) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || refresh_now(&app, true))
        .await
        .map_err(|_| "Index worker failed")?
}
/// What the latest scan of each repository read, by repository id. It is held for a
/// whole refresh, so a manual refresh and the background loop do not overlap and an
/// older scan cannot replace a newer one.
static REFRESHING: LazyLock<Mutex<HashMap<String, index::ScanCache>>> =
    LazyLock::new(Default::default);
/// Scans every repository and stores the indexes that changed. A scan reads only the
/// files that changed since the one before, unless `every_file` asks for all of them.
fn refresh_now(app: &AppHandle, every_file: bool) -> Result<(), String> {
    let mut scans = REFRESHING.locked();
    let state = app.state::<AppState>();
    let repositories = state.inner.locked().settings.repositories.clone();
    scans.retain(|id, _| !every_file && repositories.iter().any(|r| &r.id == id));
    for repository in repositories {
        let index = index::scan_with(
            &repository.root,
            &repository.id,
            &repository.exclusions,
            scans.entry(repository.id.clone()).or_default(),
        )?;
        store_index(&state, &repository, index, |index| {
            storage::put_index(&state.data, &repository.id, index)
        })?;
    }
    Ok(())
}
/// Held while an index is written and while settings are saved. A save can remove a
/// repository, so it must not land between the check that the repository is still
/// configured and the write of its index. `save_settings` takes it before `inner`.
static INDEX_WRITES: Mutex<()> = Mutex::new(());
/// Stores the index a scan of `repository` produced, unless the repository was removed
/// or changed during the scan. `write` saves it to the database and runs without the
/// lock on `inner`, because a large index takes long enough to write that a recording
/// started meanwhile would wait. A scan that found what is already stored keeps the
/// index in memory, so the recordings that follow share its terms, and records only
/// the time.
fn store_index(
    state: &AppState,
    repository: &storage::Repository,
    index: index::Index,
    write: impl FnOnce(&index::Index) -> Result<(), String>,
) -> Result<(), String> {
    let _writing = INDEX_WRITES.locked();
    let configured = state.inner.locked().settings.repositories.iter().any(|r| {
        r.id == repository.id && r.root == repository.root && r.exclusions == repository.exclusions
    });
    if !configured {
        return Ok(());
    }
    let stored = state.indexes.locked().get(&repository.id).cloned();
    if stored.as_deref() == Some(&index) {
        return storage::touch_index(&state.data, &repository.id);
    }
    write(&index)?;
    let name = repository.root.file_name().map_or_else(
        || repository.id.clone(),
        |n| n.to_string_lossy().into_owned(),
    );
    let before = stored.as_deref().map(|stored| storage::IndexStatus {
        available: stored.available,
        incomplete: stored.incomplete,
        skipped: stored.skipped,
        entries: stored.entries.len(),
    });
    if let Some(message) = index_message(&name, before.as_ref(), &index) {
        log::info("index", &message);
    }
    state
        .indexes
        .locked()
        .insert(repository.id.clone(), Arc::new(index));
    Ok(())
}
#[tauri::command]
pub fn start(app: AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let (send, receive) = mpsc::channel();
    let mut inner = state.inner.locked();
    if inner.capturing_shortcut {
        return Err("Finish choosing your shortcut before recording".into());
    }
    if cfg!(target_os = "macos") && platform::microphone_status() != "granted" {
        return Err("Enable Conch microphone access in Setup before recording".into());
    }
    let snapshot = storage::snapshot_reusing(
        &inner.settings,
        &state.indexes.locked(),
        &mut state.terms.locked(),
    );
    let worker = inference::new_worker();
    let (model, recognize, clean) = recognition_for(&state, &snapshot, &worker)?;
    let generation = inner.session.start()?;
    inner.stop = Some(send);
    inner.error.clear();
    inner.retry = None;
    inner.worker = worker.clone();
    inner.audio_ready = false;
    inner.recording_since = None;
    inner.stopped = None;
    inner.indicator_notice = None;
    inner.indicator_menu = false;
    let microphone = inner.settings.microphone.clone();
    let level = inner.level.clone();
    level.store(0, std::sync::atomic::Ordering::Relaxed);
    let warm = {
        let (workers, model, worker) = (state.workers.clone(), model.clone(), worker.clone());
        move || {
            let _ = inference::preload(&workers, &model, Kind::Whisper, &worker, false);
        }
    };
    let transcriber = Transcriber::with(warm, recognize, clean);
    inner.live = Some(Live {
        snapshot: snapshot.clone(),
        switcher: transcriber.switcher(),
    });
    drop(inner);
    crate::computer::quiet(&app);
    crate::indicator::wake();
    let hold = platform::Hold::begin();
    std::thread::spawn(platform::prepare);
    warm_terms(&snapshot);
    warm_cleanup(&state, &snapshot, &worker);
    let handle = app.clone();
    std::thread::spawn(move || {
        let _hold = hold;
        let mut chunker = Chunker::default();
        let state = handle.state::<AppState>();
        let captured = audio::capture(
            &state.microphone,
            &microphone,
            receive,
            || {
                let state = handle.state::<AppState>();
                let mut inner = state.inner.locked();
                if inner.session.generation == generation {
                    inner.audio_ready = true;
                    inner.recording_since = Some(Instant::now());
                    drop(inner);
                    crate::indicator::wake();
                }
            },
            level,
            |samples| {
                if let Some(range) = chunker.poll(samples) {
                    transcriber.push(samples[range].to_vec());
                } else if SPECULATE && let Some(range) = chunker.settle(samples) {
                    transcriber.speculate(range.clone(), samples[range].to_vec());
                }
            },
        );
        match captured {
            Ok(Some(recording)) => {
                let recording = Arc::new(recording);
                let samples = &recording.samples;
                let reuse = if SPECULATE {
                    chunker.settled(samples)
                } else {
                    None
                };
                if let Some(range) = chunker.tail(samples) {
                    transcriber.push_tail(samples[range].to_vec(), reuse);
                }
                let snapshot = {
                    let mut inner = state.inner.locked();
                    if inner.session.generation != generation {
                        return;
                    }
                    inner.recorded_seconds = inner
                        .recording_since
                        .map(|at| at.elapsed().as_secs())
                        .unwrap_or(0);
                    if inner.session.phase == Phase::Recording {
                        inner.session.finish();
                        inner.stopped = Some(Instant::now());
                    }
                    inner.stop = None;
                    // A profile switch during the recording replaced the snapshot.
                    let snapshot = inner.live.take().map_or(snapshot, |live| live.snapshot);
                    inner.indicator_menu = false;
                    inner.retry = Some((recording.clone(), snapshot.clone()));
                    snapshot
                };
                process(&handle, generation, recording, snapshot, Some(transcriber));
            }
            Ok(None) => (),
            Err(error) => {
                log::error("audio", &error);
                let mut inner = state.inner.locked();
                if inner.session.generation == generation {
                    inner.session.cancel();
                    inner.live = None;
                    inner.indicator_menu = false;
                    inner.indicator_notice = Some((Instant::now(), error.clone()));
                    inner.error = error;
                    inner.stop = None;
                }
            }
        }
    });
    Ok(())
}
#[tauri::command]
pub fn finish(state: State<'_, AppState>) -> Result<(), String> {
    let mut inner = state.inner.locked();
    inner.recorded_seconds = inner
        .recording_since
        .map(|at| at.elapsed().as_secs())
        .unwrap_or(0);
    if inner.session.finish()
        && let Some(stop) = inner.stop.take()
    {
        inner.stopped = Some(Instant::now());
        let _ = stop.send(true);
    }
    crate::indicator::wake();
    Ok(())
}
#[tauri::command]
pub fn cancel(app: AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let worker = {
        let mut inner = state.inner.locked();
        inner.session.cancel();
        inner.indicator_notice = None;
        inner.retry = None;
        inner.live = None;
        inner.indicator_menu = false;
        if let Some(stop) = inner.stop.take() {
            let _ = stop.send(false);
        }
        inner.worker.clone()
    };
    crate::indicator::wake();
    inference::stop(&worker);
    Ok(())
}
/// Makes `id` the active profile. A recording in progress switches to it, and
/// the audio heard so far is recognized again with it in the background.
/// `from_indicator` returns focus to the app being dictated into, in case the
/// click on the recording indicator activated Conch.
#[tauri::command]
pub fn choose_profile(
    state: State<'_, AppState>,
    id: String,
    from_indicator: Option<bool>,
) -> Result<(), String> {
    let switched = switch_profile(&state, &id);
    if from_indicator.unwrap_or(false) {
        platform::return_focus();
    }
    switched
}
pub fn switch_profile(state: &AppState, id: &str) -> Result<(), String> {
    let mut inner = state.inner.locked();
    let profile = inner
        .settings
        .profiles
        .iter()
        .find(|p| p.id == id)
        .ok_or("That profile no longer exists")?
        .clone();
    if inner.session.phase == Phase::Processing {
        return Err("Wait for the result before switching profiles".into());
    }
    let mut settings = inner.settings.clone();
    settings.active_profile = profile.id.clone();
    let recording = inner.session.phase == Phase::Recording && inner.live.is_some();
    let switch = if recording {
        let snapshot = storage::snapshot_reusing(
            &settings,
            &state.indexes.locked(),
            &mut state.terms.locked(),
        );
        let (_, recognize, clean) = recognition_for(state, &snapshot, &inner.worker)
            .map_err(|_| format!("Download the recognition model of {} first", profile.name))?;
        Some((snapshot, recognize, clean))
    } else {
        None
    };
    storage::save(&state.data, &settings)?;
    inner.settings = settings;
    inner.indicator_menu = false;
    if let Some((snapshot, recognize, clean)) = switch
        && let Some(live) = inner.live.as_mut()
    {
        live.switcher.switch(recognize, clean);
        live.snapshot = snapshot.clone();
        let worker = inner.worker.clone();
        drop(inner);
        log::info(
            "dictation",
            "Switched the recording to another profile; recognizing the audio so far again",
        );
        warm_terms(&snapshot);
        warm_cleanup(state, &snapshot, &worker);
    }
    Ok(())
}
/// Opens or closes the profile list on the recording indicator. It opens only
/// while recording with more than one profile.
#[tauri::command]
pub fn indicator_menu(state: State<'_, AppState>, open: bool) {
    let mut inner = state.inner.locked();
    inner.indicator_menu =
        open && inner.session.phase == Phase::Recording && inner.settings.profiles.len() > 1;
}
/// The recognition model, chunk recognizer, and chunk cleaner a recording uses
/// with `snapshot`. Fails when the model is not installed.
fn recognition_for(
    state: &AppState,
    snapshot: &Snapshot,
    worker: &Worker,
) -> Result<(PathBuf, pipeline::Recognizer, Option<pipeline::Cleaner>), String> {
    let model = recognition_model(&state.data, &snapshot.recognizer)?;
    // With Auto-detect, the first chunk with speech fixes the language of the rest.
    let recording = inference::ChunkRecognizer::new(
        &snapshot.language,
        &state.workers,
        &model,
        &core::recognition_hint(snapshot),
        worker,
        false,
    );
    let recognize: pipeline::Recognizer = Box::new(move |wav, speculative| {
        if speculative {
            recording.transcribe_speculative(wav)
        } else {
            recording.transcribe(wav)
        }
    });
    // Enhanced cleanup runs on each chunk while the recording continues, so
    // only the tail is left to clean after the stop.
    let clean: Option<pipeline::Cleaner> = chunk_cleaning(&snapshot.enhanced, &snapshot.language)
        .then(|| {
            let (workers, data, snapshot, worker) = (
                state.workers.clone(),
                state.data.clone(),
                snapshot.clone(),
                worker.clone(),
            );
            Box::new(move |part: &str| {
                inference::enhanced_part(inference::CleanupRequest {
                    workers: &workers,
                    data: &data,
                    snapshot: &snapshot,
                    raw: part,
                    worker: &worker,
                    cpu: false,
                })
            }) as pipeline::Cleaner
        });
    Ok((model, recognize, clean))
}
/// Recognizes a request to computer use as the active profile recognizes dictation. Its model
/// is loaded before this returns.
pub fn request_recognizer(state: &AppState) -> Result<pipeline::Recognizer, String> {
    let snapshot = {
        let inner = state.inner.locked();
        storage::snapshot_reusing(
            &inner.settings,
            &state.indexes.locked(),
            &mut state.terms.locked(),
        )
    };
    let worker = inference::new_worker();
    let (model, recognize, _) = recognition_for(state, &snapshot, &worker)?;
    inference::preload(&state.workers, &model, Kind::Whisper, &worker, false)?;
    Ok(recognize)
}
/// Recognizes the start of what an open microphone hears, to find a wake word. The smallest model
/// that is installed does this, because it runs on everything that is said. `hint` holds words
/// that it should expect.
pub fn wake_recognizer(state: &AppState, hint: &str) -> Result<pipeline::Recognizer, String> {
    let language = state.inner.locked().settings.active().language.clone();
    let model = inference::RECOGNIZERS
        .iter()
        .filter(|model| model.supports(&language))
        .filter(|model| inference::missing(&state.data, model.id).is_ok_and(|m| m.is_empty()))
        .min_by_key(|model| model.size)
        .ok_or("Download a recognition model under Dictation > Profiles first")?;
    let worker = inference::new_worker();
    let recognizer = inference::ChunkRecognizer::new(
        &language,
        &state.workers,
        &state.data.join(model.name),
        hint,
        &worker,
        false,
    );
    Ok(Box::new(move |wav, _| {
        recognizer.transcribe_speculative(wav)
    }))
}
/// Opens the input for the Microphone setting `wanted` in the background, so
/// the next recording starts without opening it. Waits for microphone access,
/// so opening the input never asks for it.
fn prepare_microphone(app: &AppHandle, wanted: String) {
    if platform::microphone_status() == "granted" {
        let app = app.clone();
        std::thread::spawn(move || app.state::<AppState>().microphone.prepare(&wanted));
    }
}
/// Builds the lookup tables of the snapshot's indexed terms while the user speaks, so
/// preparing the result does not wait for them.
fn warm_terms(snapshot: &Snapshot) {
    let snapshot = snapshot.clone();
    std::thread::spawn(move || snapshot.vocabulary.warm(&snapshot.language));
}
/// Loads managed S1-mini while the user speaks, when the recording cleans with it.
fn warm_cleanup(state: &AppState, snapshot: &Snapshot, worker: &Worker) {
    if chunk_cleaning(&snapshot.enhanced, &snapshot.language) && snapshot.enhanced == "managed" {
        let (workers, worker) = (state.workers.clone(), worker.clone());
        let model = state.data.join(inference::CLEANUP.name);
        std::thread::spawn(move || {
            if inference::preload(&workers, &model, Kind::Llama, &worker, false).is_ok() {
                inference::warm_cleanup(&workers, &model, &worker);
            }
        });
    }
}
/// Path of the selected recognizer once it and the voice detection model are
/// on disk.
fn recognition_model(data: &std::path::Path, recognizer: &str) -> Result<PathBuf, String> {
    let model = inference::recognizer(recognizer)
        .ok_or("Choose a recognition model under Dictation > Profiles")?;
    if !inference::missing(data, model.id)?.is_empty() {
        return Err("Download the recognition model before recording".into());
    }
    Ok(data.join(model.name))
}
fn process(
    app: &AppHandle,
    generation: u64,
    recording: Arc<audio::Captured>,
    snapshot: Snapshot,
    chunked: Option<Transcriber>,
) {
    let state = app.state::<AppState>();
    let (worker, model, stopped) = {
        let mut inner = state.inner.locked();
        if inner.session.generation != generation {
            return;
        }
        (
            inner.worker.clone(),
            recognition_model(&state.data, &snapshot.recognizer),
            inner.stopped.take(),
        )
    };
    let mut watch = Stopwatch::start(stopped.unwrap_or_else(Instant::now));
    if stopped.is_some() {
        watch.lap("capture");
    }
    let mut speculative = false;
    // Enhanced cleanup of each chunk, when it ran during the recording.
    let mut cleaned = None;
    let mut recognized_at = None;
    // Chunks were recognized during the recording. If that failed, recognize
    // the whole recording once, as Retry does.
    let recognition = match chunked.map(|live| live.finish_for(&snapshot)) {
        Some(Ok(done)) => {
            speculative = done.speculative;
            cleaned = usable_cleaning(&done.parts, done.cleaned, &snapshot);
            recognized_at = Some(done.recognized_at);
            Ok(done.text)
        }
        _ => model.and_then(|model| {
            inference::transcribe(
                &state.workers,
                &model,
                recording.wav()?,
                &core::recognition_hint(&snapshot),
                &snapshot.language,
                &worker,
                false,
            )
        }),
    };
    let recognition_stage = if speculative {
        "recognition (speculative)"
    } else {
        "recognition"
    };
    match recognized_at {
        // Cleaning the tail ran after this and ends at `finish`.
        Some(at) => watch.lap_at(recognition_stage, at),
        None => watch.lap(recognition_stage),
    }
    if cleaned.is_some() {
        watch.lap("cleanup");
        note_model_time(&mut watch, &worker);
    }
    let raw = match recognition {
        Ok(raw) if !raw.trim().is_empty() => raw,
        Ok(_) => {
            failed(app, generation, "No speech recognized".into());
            return;
        }
        Err(error) => {
            failed(app, generation, error);
            return;
        }
    };
    if state.inner.locked().session.generation != generation {
        return;
    }
    let mut result = core::prepare(&raw, &snapshot);
    watch.lap("preparation");
    if snapshot.enhanced != "disabled" {
        let cleaned_during_recording = cleaned.is_some();
        let outcome = cleaned.unwrap_or_else(|| {
            inference::enhanced(inference::CleanupRequest {
                workers: &state.workers,
                data: &state.data,
                snapshot: &snapshot,
                raw: &raw,
                worker: &worker,
                cpu: false,
            })
        });
        if let Err(error) = &outcome {
            log::error("cleanup", error);
        }
        apply_enhanced(&mut result, outcome, &snapshot);
        if !cleaned_during_recording {
            watch.lap("cleanup");
            note_model_time(&mut watch, &worker);
        }
    }
    deliver_result(
        &state,
        generation,
        result,
        &mut watch,
        &mut platform::NativeDesktop::default(),
    );
}
/// Delivers the prepared result of recording `generation` and makes it the current
/// result. Nothing is delivered for a recording that was cancelled before this.
///
/// The lock on `inner` is free while the text is delivered.
/// Reading the focused field waits on the app being dictated into, for seconds when
/// that app is still building its accessibility tree, and the interface, the shortcut,
/// and the recording indicator all wait on the lock. The phase stays Processing until
/// the result is stored, so nothing else starts in between.
fn deliver_result(
    state: &AppState,
    generation: u64,
    mut result: ResultText,
    watch: &mut Stopwatch,
    desktop: &mut impl Desktop,
) {
    let paste = {
        let inner = state.inner.locked();
        if inner.session.generation != generation || inner.session.phase != Phase::Processing {
            return;
        }
        inner.settings.auto_paste
    };
    let delivered = delivery::deliver(desktop, &result.text, paste);
    watch.lap("delivery");
    log::record(
        log::Level::Info,
        "dictation",
        &watch.headline(),
        Some(&watch.detail()),
    );
    let mut notice = None;
    let mut failure = None;
    match delivered {
        Ok(status) => {
            notice = crate::indicator::delivery_notice(&status, result.text.is_empty());
            let level = if notice.is_some() {
                log::Level::Warn
            } else {
                log::Level::Info
            };
            log::record(level, "delivery", &status, None);
            result.status.push_str(&format!(". {status}"));
        }
        Err(error) => {
            log::error("delivery", &error);
            failure = Some(error);
        }
    }
    let mut inner = state.inner.locked();
    let current = inner.session.complete(generation);
    // A cancel during delivery cannot take the paste back, so the text stays the
    // current result, unless another recording has started since: that one owns the
    // result, its history entry, and the retry.
    let cancelled = !current
        && inner.session.phase == Phase::Idle
        && inner.session.generation == generation + 1;
    if !current && !cancelled {
        return;
    }
    if current {
        inner.indicator_notice = notice.map(|text| (Instant::now(), text));
        if let Some(error) = failure {
            inner.error = error;
        }
        inner.retry = None;
    }
    // The setting is read now, under the lock, so a save after a cancel is honored.
    match history::record(&state.data, inner.settings.keep_history, &result) {
        Ok(id) => inner.history_id = id,
        Err(error) => {
            log::error("history", &error);
            inner.history_id = None;
            if current && inner.error.is_empty() {
                inner.error = error;
            }
        }
    }
    inner.result = Some(result);
}
/// Whether the recording flow recognizes the audio since the last chunk
/// before the stop (`Chunker::settle`, `Transcriber::speculate`). It is off:
/// a speculation still running at the stop delays the tail, because
/// `whisper-server` cannot cancel a request. With a pause of 0.35 to 0.5 s, a
/// short last phrase and a quick release, it raised the median wait for the
/// cleaned text from 1884 to 2207 ms (23 of 32 runs more than 150 ms slower).
const SPECULATE: bool = false;
/// Shows the time the cleanup model reported for its latest request next to
/// the cleanup stage, so a slow model shows apart from slow work around it.
fn note_model_time(watch: &mut Stopwatch, worker: &inference::Worker) {
    if let Some(time) = inference::cleanup_model_time(worker) {
        watch.note(format!("model {} ms", time.as_millis()));
    }
}
/// The cleaning done during the recording, unless a mapping or a quotation
/// spans two parts. Each part was masked alone, so such a span was not
/// protected, and the whole text is cleaned after the stop instead.
fn usable_cleaning(
    parts: &[String],
    cleaned: Option<Result<String, String>>,
    snapshot: &Snapshot,
) -> Option<Result<String, String>> {
    cleaned.filter(|_| core::parts_mask_like_whole(parts, snapshot))
}
/// Puts the outcome of Enhanced cleanup into the prepared result: the cleaned
/// text on success, or the Basic text and the reason on failure.
fn apply_enhanced(
    result: &mut core::ResultText,
    outcome: Result<String, String>,
    snapshot: &Snapshot,
) {
    match outcome {
        Ok(text) => {
            result.text = text;
            result.edits.clear();
            result.suggestions = core::suggestions(&result.text, snapshot);
            core::auto_accept(result, snapshot);
            result.status = "Enhanced cleanup completed; semantic equivalence is unverified".into();
        }
        Err(error) => result.status = error,
    }
}
/// Whether microphone access was granted since the previous permission
/// reading. The first reading is at launch, which prepares the microphone itself.
fn microphone_granted(before: Option<&(bool, String)>, now: &(bool, String)) -> bool {
    before.is_some_and(|before| before.1 != "granted") && now.1 == "granted"
}
/// The log entries for a change in the permissions Conch reads while it runs.
/// The first reading states them; later ones report only what changed.
fn permission_changes(
    before: Option<&(bool, String)>,
    now: &(bool, String),
) -> Vec<(log::Level, String)> {
    let Some(before) = before else {
        let accessibility = if now.0 { "granted" } else { "not granted" };
        return vec![(
            log::Level::Info,
            format!(
                "Accessibility access is {accessibility} and microphone access is {}",
                now.1
            ),
        )];
    };
    let mut changes = vec![];
    if before.0 != now.0 {
        changes.push(if now.0 {
            (log::Level::Info, "Accessibility access was granted".into())
        } else {
            (
                log::Level::Warn,
                "Accessibility access was turned off".into(),
            )
        });
    }
    if before.1 != now.1 {
        let level = if now.1 == "granted" {
            log::Level::Info
        } else {
            log::Level::Warn
        };
        changes.push((level, format!("Microphone access changed to {}", now.1)));
    }
    changes
}
/// `4212` as `4,212`.
fn thousands(n: usize) -> String {
    let digits = n.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    grouped
}
fn plural(n: usize, one: &str, many: &str) -> String {
    format!("{} {}", thousands(n), if n == 1 { one } else { many })
}
/// The log line for a repository index, or nothing when a rescan found what
/// the stored index already holds.
fn index_message(
    name: &str,
    before: Option<&storage::IndexStatus>,
    index: &index::Index,
) -> Option<String> {
    let terms = index.entries.len();
    if before.is_some_and(|b| {
        b.entries == terms
            && b.skipped == index.skipped
            && b.incomplete == index.incomplete
            && b.available == index.available
    }) {
        return None;
    }
    if !index.available {
        return Some(format!("Cannot index {name}: the folder is unavailable"));
    }
    let mut message = format!("Indexed {name}: {}", plural(terms, "term", "terms"));
    if index.skipped > 0 {
        message.push_str(&format!(
            ", {} skipped",
            plural(index.skipped, "symbol extraction", "symbol extractions")
        ));
    }
    if index.incomplete {
        message.push_str(", incomplete");
    }
    Some(message)
}
fn failed(app: &AppHandle, generation: u64, error: String) {
    let level = if error.starts_with("No speech recognized") {
        log::Level::Info
    } else {
        log::Level::Error
    };
    log::record(level, "dictation", &error, None);
    let state = app.state::<AppState>();
    let mut inner = state.inner.locked();
    if inner.session.generation == generation {
        inner.session.phase = Phase::Idle;
        inner.indicator_notice = Some((Instant::now(), error.clone()));
        inner.error = error;
    }
}
#[tauri::command]
pub fn retry(app: AppHandle) -> Result<(), String> {
    let state = app.state::<AppState>();
    let mut inner = state.inner.locked();
    let (recording, snapshot) = inner.retry.clone().ok_or("No failed recording to retry")?;
    let generation = inner.session.start()?;
    log::info("dictation", "Retrying the last recording");
    inner.session.finish();
    inner.error.clear();
    inner.worker = inference::new_worker();
    drop(inner);
    let hold = platform::Hold::begin();
    std::thread::spawn(move || {
        let _hold = hold;
        process(&app, generation, recording, snapshot, None)
    });
    Ok(())
}
#[tauri::command]
pub fn edit(state: State<'_, AppState>, text: String) -> Result<(), String> {
    if text.len() > 100_000 {
        return Err("Result is too long".into());
    }
    let mut inner = state.inner.locked();
    if inner.session.phase != Phase::Idle {
        return Err("Finish or cancel before editing the result".into());
    }
    let result = inner.result.as_mut().ok_or("No result")?;
    core::edit_result(result, text);
    sync_history(&state.data, &inner)
}
/// Saves the current result's text to its history entry after the result changed.
fn sync_history(data: &std::path::Path, inner: &Inner) -> Result<(), String> {
    match (inner.history_id, &inner.result) {
        (Some(id), Some(result)) => history::set_text(data, id, &result.text),
        _ => Ok(()),
    }
}
#[tauri::command]
pub fn accept(
    state: State<'_, AppState>,
    suggestion: core::Suggestion,
    candidate: usize,
) -> Result<(), String> {
    let mut inner = state.inner.locked();
    let result = inner.result.as_mut().ok_or("No result")?;
    let index = core::place(&result.suggestions, &suggestion)?;
    core::accept_suggestion(result, index, candidate)?;
    sync_history(&state.data, &inner)
}
/// Accepts a suggestion and saves a mapping so the same phrase is replaced
/// automatically from the next recording on.
#[tauri::command]
pub fn accept_always(
    state: State<'_, AppState>,
    suggestion: core::Suggestion,
    candidate: usize,
) -> Result<(), String> {
    let mut guard = state.inner.locked();
    let inner = &mut *guard;
    let result = inner.result.as_mut().ok_or("No result")?;
    let index = core::place(&result.suggestions, &suggestion)?;
    let learned = core::mapping_for(result, index, candidate)?;
    core::accept_suggestion(result, index, candidate)?;
    let known = inner.settings.mappings.iter().any(|m| {
        m.repository == learned.repository
            && m.replacement == learned.replacement
            && core::same_phrase(&m.phrase, &learned.phrase)
    });
    if !known {
        let mut settings = inner.settings.clone();
        settings.mappings.push(learned);
        storage::save(&state.data, &settings)?;
        inner.settings = settings;
    }
    sync_history(&state.data, inner)
}
#[tauri::command]
pub fn undo(state: State<'_, AppState>, edit: core::AppliedEdit) -> Result<(), String> {
    let mut inner = state.inner.locked();
    let result = inner.result.as_mut().ok_or("No result")?;
    let index = core::place(&result.edits, &edit)?;
    core::undo_edit(result, index)?;
    sync_history(&state.data, &inner)
}
#[tauri::command]
pub fn reject(state: State<'_, AppState>, suggestion: core::Suggestion) -> Result<(), String> {
    let mut inner = state.inner.locked();
    let result = inner.result.as_mut().ok_or("No result")?;
    let index = core::place(&result.suggestions, &suggestion)?;
    result.suggestions.remove(index);
    Ok(())
}
#[tauri::command]
pub fn copy(state: State<'_, AppState>, raw: bool) -> Result<(), String> {
    let inner = state.inner.locked();
    let result = inner.result.as_ref().ok_or("No result")?;
    platform::NativeDesktop::default().copy(if raw { &result.raw } else { &result.text })
}
/// One page of the history, newest first, for the History page.
#[tauri::command]
pub async fn history_page(
    app: AppHandle,
    query: String,
    offset: usize,
    limit: usize,
) -> Result<history::Page, String> {
    let dir = app.state::<AppState>().data.clone();
    tauri::async_runtime::spawn_blocking(move || {
        history::page(&dir, &query, offset, limit.min(200))
    })
    .await
    .map_err(|_| "History worker failed")?
}
fn log_store() -> Result<&'static log::Log, String> {
    log::get().ok_or_else(|| "The log is unavailable".to_string())
}
/// One page of the log, newest first, for the logs in Settings.
#[tauri::command]
pub async fn logs_page(
    level: String,
    source: String,
    query: String,
    offset: usize,
    limit: usize,
) -> Result<log::Page, String> {
    let store = log_store()?;
    tauri::async_runtime::spawn_blocking(move || {
        store.page(&level, &source, &query, offset, limit.min(200))
    })
    .await
    .map_err(|_| "Log reader failed")?
}
/// Clears the error the main window showed when the person dismissed it. An
/// error that replaced it before the click stays, so it is not lost unseen.
#[tauri::command]
pub fn dismiss_error(state: State<'_, AppState>, message: String) {
    clear_shown_error(&mut state.inner.locked().error, &message);
}
fn clear_shown_error(error: &mut String, shown: &str) {
    if error == shown {
        error.clear();
    }
}
/// Logs an error the interface showed for a failed command, so the logs in Settings
/// holds what the error banner reported.
#[tauri::command]
pub fn logs_note(message: String) {
    let text = bounded_note(&message);
    if NOTES.locked().allow(&text, Instant::now()) {
        log::warn("ui", &text);
    }
}
const NOTE_CHARS: usize = 500;
const NOTE_REPEAT: Duration = Duration::from_secs(60);
const NOTE_PER_MINUTE: usize = 20;
static NOTES: Mutex<NoteLimiter> = Mutex::new(NoteLimiter::new());
/// The first characters of a note, cut before anything else processes it.
fn bounded_note(message: &str) -> String {
    message.chars().take(NOTE_CHARS).collect()
}
/// Keeps the interface from flooding the log: a message repeated within a
/// minute and more than 20 messages in a minute are dropped.
struct NoteLimiter {
    window: Option<Instant>,
    count: usize,
    last: Option<(String, Instant)>,
}
impl NoteLimiter {
    const fn new() -> Self {
        Self {
            window: None,
            count: 0,
            last: None,
        }
    }
    fn allow(&mut self, message: &str, now: Instant) -> bool {
        if let Some((last, at)) = &self.last
            && last == message
            && now.saturating_duration_since(*at) < NOTE_REPEAT
        {
            return false;
        }
        if self
            .window
            .is_none_or(|start| now.saturating_duration_since(start) >= NOTE_REPEAT)
        {
            self.window = Some(now);
            self.count = 0;
        }
        if self.count >= NOTE_PER_MINUTE {
            return false;
        }
        self.count += 1;
        self.last = Some((message.to_owned(), now));
        true
    }
}
#[tauri::command]
pub fn logs_clear() -> Result<(), String> {
    log_store()?.clear()
}
#[tauri::command]
pub fn logs_reveal() -> Result<(), String> {
    log::reveal(log_store()?)
}
/// Copies log text the logs in Settings composed to the clipboard.
#[tauri::command]
pub fn logs_copy(text: String) -> Result<(), String> {
    platform::NativeDesktop::default().copy(&text)
}
#[tauri::command]
pub fn history_copy(state: State<'_, AppState>, id: i64, raw: bool) -> Result<(), String> {
    let entry = history::get(&state.data, id)?;
    platform::NativeDesktop::default().copy(if raw { &entry.raw } else { &entry.text })
}
#[tauri::command]
pub fn history_delete(state: State<'_, AppState>, id: i64) -> Result<(), String> {
    history::delete(&state.data, id)
}
#[tauri::command]
pub fn history_clear(state: State<'_, AppState>) -> Result<(), String> {
    history::clear(&state.data)
}
#[tauri::command]
pub async fn download(app: AppHandle, id: String) -> Result<(), String> {
    let wanted = inference::missing(&app.state::<AppState>().data, &id)?;
    {
        let state = app.state::<AppState>();
        let mut inner = state.inner.locked();
        if inner.downloading {
            return Err("A download is already active".into());
        }
        inner.downloading = true;
    }
    log::info(
        "download",
        &format!(
            "Downloading {} ({})",
            wanted.iter().map(|m| m.name).collect::<Vec<_>>().join(", "),
            megabytes(wanted.iter().map(|m| m.size).sum())
        ),
    );
    let result = tauri::async_runtime::spawn_blocking({
        let app = app.clone();
        move || {
            let state = app.state::<AppState>();
            // One progress bar across every file this download needs.
            let total: u64 = wanted.iter().map(|m| m.size).sum();
            let mut finished = 0;
            for model in wanted {
                inference::download(&state.data, model, |current, _| {
                    let _ = app.emit("model-progress", (finished + current, total));
                })?;
                finished += model.size;
            }
            Ok(())
        }
    })
    .await
    .map_err(|_| "Model download worker failed".to_string())
    .and_then(|r| r);
    app.state::<AppState>().inner.locked().downloading = false;
    match &result {
        Ok(()) => log::info(
            "download",
            &format!("Downloaded {id} and verified its checksum"),
        ),
        Err(error) => log::error("download", &format!("Download of {id} failed: {error}")),
    }
    result
}
/// `466 MB`, rounded to the nearest megabyte.
fn megabytes(bytes: u64) -> String {
    format!("{} MB", (bytes + 500_000) / 1_000_000)
}
pub fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    let data = app.path().app_local_data_dir()?;
    log::init(&data);
    log::info(
        "app",
        &format!(
            "Conch {} started on {} ({})",
            env!("CARGO_PKG_VERSION"),
            std::env::consts::OS,
            std::env::consts::ARCH
        ),
    );
    let settings = storage::load(&data)?;
    // A stored index that cannot be read is rebuilt by the first refresh.
    let indexes = storage::indexes(&data).unwrap_or_default();
    let workers = if cfg!(debug_assertions) {
        PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("workers")
    } else {
        app.path().resource_dir()?.join("workers")
    };
    inference::reap_orphans(&workers);
    let reaped = workers.clone();
    std::thread::spawn(move || {
        loop {
            std::thread::sleep(Duration::from_secs(30));
            inference::reap_idle(&reaped);
        }
    });
    app.manage(AppState {
        data,
        workers,
        inner: Mutex::new(Inner::new(settings.clone())),
        indexes: Mutex::new(indexes),
        terms: Mutex::default(),
        microphone: audio::Microphone::default(),
    });
    prepare_microphone(app.handle(), settings.microphone.clone());
    app.manage(crate::update::Tracker::new());
    if let Err(error) = crate::indicator::setup(app.handle()) {
        log::error(
            "app",
            &format!("The recording indicator is unavailable: {error}"),
        );
        app.state::<AppState>().inner.locked().error = error;
    }
    let supported_session = !cfg!(target_os = "linux")
        || (std::env::var_os("WAYLAND_DISPLAY").is_none()
            && std::env::var("XDG_SESSION_TYPE").as_deref() != Ok("wayland"));
    let shortcuts = supported_session
        && app
            .handle()
            .plugin(
                tauri_plugin_global_shortcut::Builder::new()
                    .with_handler(shortcut)
                    .build(),
            )
            .is_ok();
    if !shortcuts
        || app
            .global_shortcut()
            .register(settings.hotkey.as_str())
            .is_err()
    {
        log::error("app", "Global hotkey unavailable");
        app.state::<AppState>().inner.locked().error =
            "Global hotkey unavailable; use the recording controls".into();
    }
    crate::computer::setup(app.handle());
    if let Err(error) = crate::tray::setup(app.handle()) {
        log::error("app", &format!("The menu bar icon is unavailable: {error}"));
        app.state::<AppState>().inner.locked().error = error;
    }
    crate::update::watch(app.handle());
    let handle = app.handle().clone();
    std::thread::spawn(move || {
        use notify::Watcher;
        let (send, receive) = mpsc::channel();
        let mut watcher = notify::recommended_watcher(move |event| {
            let _ = send.send(event);
        })
        .ok();
        let mut schedule = crate::watch::Schedule::default();
        // Each watched root and whether it existed. A folder that appears or
        // disappears is watched again and indexed again.
        let mut roots: Vec<(PathBuf, bool)> = vec![];
        // Whether every existing root is watched. Otherwise the loop polls.
        let mut watching_all = false;
        // The roots as configured and as resolved, since events carry resolved paths.
        let mut prefixes: Vec<PathBuf> = vec![];
        let mut logged_failure = String::new();
        loop {
            let repositories = handle
                .state::<AppState>()
                .inner
                .locked()
                .settings
                .repositories
                .clone();
            if let Some(watcher) = watcher.as_mut() {
                let current: Vec<_> = repositories
                    .iter()
                    .map(|r| (r.root.clone(), r.root.is_dir()))
                    .collect();
                if roots != current {
                    for (root, _) in &roots {
                        let _ = watcher.unwatch(root);
                    }
                    // A missing root has nothing to index until it appears.
                    watching_all = current.iter().all(|(root, exists)| {
                        watcher
                            .watch(root, notify::RecursiveMode::Recursive)
                            .is_ok()
                            || !exists
                    });
                    prefixes = current
                        .iter()
                        .flat_map(|(root, _)| [root.clone()].into_iter().chain(root.canonicalize()))
                        .collect();
                    roots = current;
                    schedule.files_changed();
                }
            }
            if schedule.due(&repositories, watching_all, Instant::now()) {
                let refreshed = refresh_now(&handle, false);
                match &refreshed {
                    Ok(()) => logged_failure.clear(),
                    Err(error) => {
                        // A failed refresh is retried every 30 seconds; log it once.
                        if &logged_failure != error {
                            log::error("index", &format!("Index refresh failed: {error}"));
                            logged_failure = error.clone();
                        }
                        handle.state::<AppState>().inner.locked().error =
                            format!("Index refresh failed: {error}");
                    }
                }
                schedule.refreshed(&repositories, refreshed.is_ok(), Instant::now());
            }
            // Settings are read again every two seconds, so an added repository
            // is indexed without waiting for a file change.
            let event = match receive.recv_timeout(Duration::from_secs(2)) {
                Ok(event) => event,
                Err(mpsc::RecvTimeoutError::Timeout) => continue,
                // Without a watcher the channel is closed and returns at once.
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    std::thread::sleep(Duration::from_secs(2));
                    continue;
                }
            };
            let mut relevant = crate::watch::relevant(&event, &prefixes);
            // One save or checkout produces a burst of events.
            std::thread::sleep(Duration::from_millis(500));
            while let Ok(event) = receive.try_recv() {
                relevant |= crate::watch::relevant(&event, &prefixes);
            }
            if relevant {
                schedule.files_changed();
            }
        }
    });
    Ok(())
}
pub fn shortcut(
    app: &AppHandle,
    key: &Shortcut,
    event: tauri_plugin_global_shortcut::ShortcutEvent,
) {
    let state = app.state::<AppState>();
    let (settings, capturing) = {
        let inner = state.inner.locked();
        (inner.settings.clone(), inner.capturing_shortcut)
    };
    let down = event.state == ShortcutState::Pressed;
    match crate::shortcuts::purpose(key, &settings, capturing) {
        Use::Dictate => {}
        Use::Widget => return crate::computer::key(app, down),
        Use::Stop if down => return crate::computer::escape(app),
        _ => return,
    }
    let action = {
        let mut inner = state.inner.locked();
        inner.session.key(down, settings.activation == "toggle")
    };
    match action {
        Some("start") => {
            if let Err(error) = start(app.clone()) {
                log::warn("dictation", &error);
                let state = app.state::<AppState>();
                let mut inner = state.inner.locked();
                inner.indicator_notice = Some((Instant::now(), error.clone()));
                inner.error = error;
                crate::indicator::wake();
            }
        }
        Some("finish") => {
            let _ = finish(state);
        }
        _ => (),
    }
}

#[tauri::command]
pub fn indicator_state(app: AppHandle) -> crate::indicator::Indicator {
    crate::indicator::state(&app)
}
/// Names of the input devices, read when Settings opens and not on every poll.
#[tauri::command]
pub async fn microphones() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(audio::input_names)
        .await
        .map_err(|_| "Cannot list microphones".to_string())
}
#[tauri::command]
pub async fn request_microphone() -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(platform::request_microphone)
        .await
        .map_err(|_| "Microphone permission request failed")?
}
#[tauri::command]
pub fn request_accessibility() -> Result<(), String> {
    platform::request_accessibility()
}
#[tauri::command]
pub async fn choose_repository(app: AppHandle) -> Result<Option<String>, String> {
    use tauri_plugin_dialog::DialogExt;
    tauri::async_runtime::spawn_blocking(move || {
        app.dialog()
            .file()
            .set_title("Choose a repository")
            .blocking_pick_folder()
            .map(|path| {
                path.into_path()
                    .map(|p| p.to_string_lossy().to_string())
                    .map_err(|_| "Unsupported repository path".to_string())
            })
            .transpose()
    })
    .await
    .map_err(|_| "Folder picker failed")?
}
#[tauri::command]
pub fn shortcut_capture(
    app: AppHandle,
    state: State<'_, AppState>,
    active: bool,
) -> Result<(), String> {
    let mut inner = state.inner.locked();
    if inner.session.phase != Phase::Idle {
        return Err("Finish or cancel your recording before choosing a shortcut".into());
    }
    let available = app
        .try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>()
        .is_some();
    if active {
        if inner.capturing_shortcut {
            return Ok(());
        }
        if available {
            let registry = &mut crate::shortcuts::NativeRegistry(&app);
            inner.paused_shortcuts = crate::shortcuts::pause_all(registry, &inner.settings)?;
        }
        inner.capturing_shortcut = true;
    } else if inner.capturing_shortcut {
        inner.capturing_shortcut = false;
        inner.session.pressed = false;
        let paused = std::mem::take(&mut inner.paused_shortcuts);
        crate::shortcuts::resume_all(&mut crate::shortcuts::NativeRegistry(&app), paused)?;
    }
    Ok(())
}

#[tauri::command]
pub fn repair_accessibility(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    let inner = state.inner.locked();
    if inner.session.phase != Phase::Idle || inner.downloading || inner.capturing_shortcut {
        return Err("Finish active work before repairing Accessibility access".into());
    }
    platform::repair_accessibility(&app.config().identifier)
}
#[tauri::command]
pub fn restart_for_accessibility(app: AppHandle, state: State<'_, AppState>) -> Result<(), String> {
    {
        let inner = state.inner.locked();
        if inner.session.phase != Phase::Idle || inner.downloading || inner.capturing_shortcut {
            return Err("Finish active work before restarting Conch".into());
        }
    }
    app.request_restart();
    Ok(())
}

#[tauri::command]
pub fn set_hotkey(app: AppHandle, hotkey: String) -> Result<(), String> {
    change_shortcut(
        &app,
        |settings| settings.hotkey = hotkey,
        |settings| Some(&settings.hotkey),
    )
}
/// Makes a change that moves one shortcut, registers it, and saves the settings. `key` names
/// the shortcut, or nothing while it is off.
pub fn change_shortcut(
    app: &AppHandle,
    edit: impl FnOnce(&mut Settings),
    key: impl Fn(&Settings) -> Option<&str>,
) -> Result<(), String> {
    if app
        .try_state::<tauri_plugin_global_shortcut::GlobalShortcut<tauri::Wry>>()
        .is_none()
    {
        return Err("Global shortcuts are unavailable on this desktop".into());
    }
    let state = app.state::<AppState>();
    let registry = &mut crate::shortcuts::NativeRegistry(app);
    move_shortcut(&state, registry, edit, key)
}
fn move_shortcut(
    state: &AppState,
    registry: &mut impl crate::shortcuts::Registry,
    edit: impl FnOnce(&mut Settings),
    key: impl Fn(&Settings) -> Option<&str>,
) -> Result<(), String> {
    let mut inner = state.inner.locked();
    if inner.session.phase != Phase::Idle {
        return Err("Finish or cancel your recording before changing the shortcut".into());
    }
    let mut settings = inner.settings.clone();
    edit(&mut settings);
    crate::shortcuts::check_distinct(&settings)?;
    let old = key(&inner.settings).unwrap_or_default().to_string();
    let save = || storage::save(&state.data, &settings);
    match key(&settings) {
        Some(new) => crate::shortcuts::replace(registry, &old, new, save)?,
        None => {
            let paused = crate::shortcuts::pause(registry, &old)?;
            if let Err(error) = save() {
                let _ = paused.map(|key| crate::shortcuts::resume(registry, key));
                return Err(error);
            }
        }
    }
    inner.settings = settings;
    inner.capturing_shortcut = false;
    inner.session.pressed = false;
    let old = old.parse::<Shortcut>().ok().map(|key| key.id());
    for paused in std::mem::take(&mut inner.paused_shortcuts) {
        if Some(paused.id()) != old {
            crate::shortcuts::resume(registry, paused)?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn dismissing_an_error_keeps_a_different_one_that_replaced_it() {
        let mut error = "Index refresh failed: disk full".to_string();
        clear_shown_error(&mut error, "No speech recognized");
        assert_eq!(error, "Index refresh failed: disk full");
        clear_shown_error(&mut error, "Index refresh failed: disk full");
        assert_eq!(error, "");
    }
    #[test]
    fn cleaned_parts_are_used_only_when_they_protect_what_the_whole_text_protects() {
        let snapshot = Snapshot {
            mappings: vec![core::Mapping {
                phrase: "alpha beta".into(),
                replacement: "Widget".into(),
                repository: None,
                enabled: true,
            }],
            ..Default::default()
        };
        let cleaned = Some(Ok("Say alpha beta.".to_string()));
        let parts = |texts: &[&str]| texts.iter().map(|t| t.to_string()).collect::<Vec<_>>();
        assert_eq!(
            usable_cleaning(&parts(&["say alpha", "beta."]), cleaned.clone(), &snapshot),
            None
        );
        assert_eq!(
            usable_cleaning(&parts(&["say alpha beta."]), cleaned.clone(), &snapshot),
            cleaned
        );
        assert_eq!(
            usable_cleaning(&parts(&["say alpha", "beta."]), None, &snapshot),
            None
        );
    }
    #[test]
    fn enhanced_cleanup_replaces_the_prepared_text_and_a_failure_keeps_it() {
        let snapshot = Snapshot::default();
        let mut result = core::prepare("hello world", &snapshot);
        apply_enhanced(&mut result, Ok("Hello, world.".into()), &snapshot);
        assert_eq!(result.text, "Hello, world.");
        assert!(result.edits.is_empty());
        assert_eq!(
            result.status,
            "Enhanced cleanup completed; semantic equivalence is unverified"
        );
        let mut result = core::prepare("hello world", &snapshot);
        apply_enhanced(
            &mut result,
            Err("Cleanup failed; using Basic".into()),
            &snapshot,
        );
        assert_eq!(result.text, "hello world");
        assert_eq!(result.status, "Cleanup failed; using Basic");
    }
    #[test]
    fn every_profile_must_name_an_offered_recognition_model() {
        let mut settings = Settings::default();
        assert!(choices_valid(&settings));
        settings.profiles.push(storage::Profile {
            id: "second".into(),
            name: "Second".into(),
            ..Default::default()
        });
        for id in ["base.en", "small.en"] {
            settings.profiles[1].recognizer = id.into();
            assert!(choices_valid(&settings));
        }
        settings.profiles[1].recognizer = "large-v3".into();
        assert!(!choices_valid(&settings));
    }
    #[test]
    fn settings_need_a_profile_and_every_profile_a_name() {
        let mut settings = Settings::default();
        settings.profiles[0].name = "  ".into();
        assert!(!choices_valid(&settings));
        settings.profiles.clear();
        assert!(!choices_valid(&settings));
    }
    #[test]
    fn managed_cleanup_runs_on_chunks_only_for_a_language_it_supports() {
        assert!(chunk_cleaning("managed", "en"));
        assert!(!chunk_cleaning("managed", "fr"));
        assert!(!chunk_cleaning("managed", "auto"));
        assert!(chunk_cleaning("local", "fr"));
        assert!(chunk_cleaning("claude", "auto"));
        assert!(chunk_cleaning("codex", "fr"));
        assert!(!chunk_cleaning("disabled", "en"));
    }
    #[test]
    fn the_model_must_be_offered_for_the_language() {
        let with = |recognizer: &str, language: &str| {
            choices_valid(&Settings {
                profiles: vec![storage::Profile {
                    recognizer: recognizer.into(),
                    language: language.into(),
                    ..Default::default()
                }],
                ..Default::default()
            })
        };
        assert!(with("small.en", "en"));
        assert!(!with("small.en", "fr"));
        assert!(!with("small.en", "auto"));
        assert!(with("small", "fr"));
        assert!(!with("small", "en"));
        assert!(!with("tiny", "en"));
        assert!(with("large-v3-turbo", "en"));
        assert!(with("large-v3-turbo", "auto"));
        assert!(with("large-v3-turbo", "yue"));
        assert!(!with("small", "yue"));
        assert!(!with("tiny", "yue"));
        assert!(!with("small", "xx"));
        assert!(!with("small", ""));
    }
    #[test]
    fn enhanced_cleanup_is_disabled_or_one_of_four_providers() {
        let mut settings = Settings::default();
        for choice in ["disabled", "managed", "claude", "codex", "local"] {
            settings.profiles[0].enhanced = choice.into();
            assert!(choices_valid(&settings), "{choice}");
        }
        for choice in ["", "off", "basic", "enhanced", "anthropic", "remote"] {
            settings.profiles[0].enhanced = choice.into();
            assert!(!choices_valid(&settings), "{choice}");
        }
    }
    #[test]
    fn only_local_cleanup_needs_an_endpoint_and_it_must_be_on_this_device() {
        let mut cleanup = crate::core::Cleanup::default();
        for choice in ["disabled", "managed", "claude", "codex"] {
            assert!(check_enhanced(choice, &cleanup).is_ok(), "{choice}");
        }
        assert!(check_enhanced("local", &cleanup).is_err());
        cleanup.endpoint = "http://127.0.0.1:8080/v1/chat/completions".into();
        assert!(check_enhanced("local", &cleanup).is_ok());
        cleanup.endpoint = "https://api.example.com/v1/chat/completions".into();
        assert!(check_enhanced("local", &cleanup).is_err());
    }
    #[test]
    fn claude_cleanup_needs_an_offered_model() {
        let mut cleanup = crate::core::Cleanup::default();
        for model in ["claude-haiku-5-5", "claude-sonnet-5-5", "claude-opus-5-5"] {
            cleanup.claude_model = model.into();
            assert!(check_enhanced("claude", &cleanup).is_ok(), "{model}");
        }
        cleanup.claude_model = "gpt-5".into();
        assert!(check_enhanced("claude", &cleanup).is_err());
        assert!(check_enhanced("codex", &cleanup).is_ok());
    }
    #[test]
    fn recording_needs_the_selected_recognizer_and_the_voice_detection_model() {
        let dir = tempfile::tempdir().unwrap();
        let mut recognizer = "base.en";
        let error = recognition_model(dir.path(), recognizer).unwrap_err();
        assert!(error.starts_with("Download the recognition model"));
        std::fs::write(dir.path().join(inference::RECOGNIZERS[1].name), b"x").unwrap();
        assert!(recognition_model(dir.path(), recognizer).is_err());
        std::fs::write(dir.path().join(inference::VAD.name), b"x").unwrap();
        assert_eq!(
            recognition_model(dir.path(), recognizer).unwrap(),
            dir.path().join("ggml-base.en.bin")
        );
        recognizer = "small.en";
        assert!(recognition_model(dir.path(), recognizer).is_err());
        assert_eq!(
            recognition_model(dir.path(), "unknown").unwrap_err(),
            "Choose a recognition model under Dictation > Profiles"
        );
    }
    #[test]
    fn microphone_access_granted_while_conch_runs_prepares_the_microphone() {
        let reading = |microphone: &str| (true, microphone.to_string());
        assert!(microphone_granted(
            Some(&reading("unknown")),
            &reading("granted")
        ));
        assert!(microphone_granted(
            Some(&reading("denied")),
            &reading("granted")
        ));
        // Launch prepares it already, and an unchanged grant needs nothing.
        assert!(!microphone_granted(None, &reading("granted")));
        assert!(!microphone_granted(
            Some(&reading("granted")),
            &reading("granted")
        ));
        assert!(!microphone_granted(
            Some(&reading("unknown")),
            &reading("denied")
        ));
    }
    #[test]
    fn the_first_permission_reading_is_stated_and_later_ones_report_changes() {
        let granted = (true, "granted".to_string());
        let first = permission_changes(None, &granted);
        assert_eq!(
            first,
            [(
                log::Level::Info,
                "Accessibility access is granted and microphone access is granted".to_string()
            )]
        );
        assert!(permission_changes(Some(&granted), &granted).is_empty());
        let lost = (false, "granted".to_string());
        assert_eq!(
            permission_changes(Some(&granted), &lost),
            [(
                log::Level::Warn,
                "Accessibility access was turned off".to_string()
            )]
        );
        assert_eq!(
            permission_changes(Some(&lost), &granted),
            [(
                log::Level::Info,
                "Accessibility access was granted".to_string()
            )]
        );
        let denied = (true, "denied".to_string());
        assert_eq!(
            permission_changes(Some(&granted), &denied),
            [(
                log::Level::Warn,
                "Microphone access changed to denied".to_string()
            )]
        );
        let granted_again = (true, "granted".to_string());
        assert_eq!(
            permission_changes(Some(&denied), &granted_again),
            [(
                log::Level::Info,
                "Microphone access changed to granted".to_string()
            )]
        );
    }
    #[test]
    fn an_index_is_logged_once_and_again_only_when_its_contents_change() {
        let index = |terms: usize, skipped: usize| index::Index {
            entries: (0..terms)
                .map(|n| core::Vocabulary {
                    text: format!("term{n}"),
                    file: "a.rs".into(),
                    repository: "r".into(),
                })
                .collect(),
            skipped,
            incomplete: false,
            available: true,
        };
        let stored = |terms: usize, skipped: usize| storage::IndexStatus {
            available: true,
            incomplete: false,
            skipped,
            entries: terms,
        };
        assert_eq!(
            index_message("conch", None, &index(4212, 38)).as_deref(),
            Some("Indexed conch: 4,212 terms, 38 symbol extractions skipped")
        );
        assert_eq!(
            index_message("conch", None, &index(1, 0)).as_deref(),
            Some("Indexed conch: 1 term")
        );
        assert_eq!(
            index_message("conch", Some(&stored(4212, 38)), &index(4212, 38)),
            None
        );
        assert_eq!(
            index_message("conch", Some(&stored(4212, 38)), &index(4213, 38)).as_deref(),
            Some("Indexed conch: 4,213 terms, 38 symbol extractions skipped")
        );
    }
    #[test]
    fn a_note_is_cut_to_its_first_500_characters() {
        assert_eq!(bounded_note("short"), "short");
        let cut = bounded_note(&"é".repeat(5_000));
        assert_eq!(cut.chars().count(), NOTE_CHARS);
    }
    #[test]
    fn a_repeated_note_is_dropped_for_a_minute_and_a_flood_is_capped() {
        let start = Instant::now();
        let mut limiter = NoteLimiter::new();
        assert!(limiter.allow("Cannot read indexes", start));
        assert!(!limiter.allow("Cannot read indexes", start + Duration::from_secs(30)));
        assert!(limiter.allow("Cannot read indexes", start + Duration::from_secs(61)));
        let mut limiter = NoteLimiter::new();
        let allowed = (0..50)
            .filter(|n| limiter.allow(&format!("error {n}"), start + Duration::from_secs(1)))
            .count();
        assert_eq!(allowed, NOTE_PER_MINUTE);
        assert!(limiter.allow("error again", start + Duration::from_secs(62)));
    }
    /// App state over a temp data directory with a Default and a Tiny profile.
    fn profiled(dir: &std::path::Path) -> AppState {
        let mut settings = Settings::default();
        settings.profiles.push(storage::Profile {
            id: "quick".into(),
            name: "Quick".into(),
            recognizer: "tiny.en".into(),
            ..Default::default()
        });
        AppState {
            data: dir.into(),
            workers: dir.join("workers"),
            inner: Mutex::new(Inner::new(settings)),
            indexes: Mutex::new(storage::Indexes::new()),
            terms: Mutex::default(),
            microphone: audio::Microphone::default(),
        }
    }
    /// App state whose settings hold one repository at `root`, and that repository.
    fn with_repository(dir: &std::path::Path, root: &str) -> (AppState, storage::Repository) {
        let state = profiled(dir);
        let repository = storage::Repository {
            id: "r".into(),
            root: root.into(),
            exclusions: vec![],
        };
        state
            .inner
            .locked()
            .settings
            .repositories
            .push(repository.clone());
        (state, repository)
    }
    fn index_of(texts: &[&str]) -> index::Index {
        index::Index {
            entries: texts
                .iter()
                .map(|text| core::Vocabulary {
                    text: (*text).into(),
                    repository: "r".into(),
                    file: "a.ts".into(),
                })
                .collect(),
            available: true,
            ..Default::default()
        }
    }
    #[test]
    fn a_scanned_index_is_written_without_the_lock_that_recording_needs() {
        let dir = tempfile::tempdir().unwrap();
        let (state, repository) = with_repository(dir.path(), "/work/app");
        let mut written = false;
        store_index(&state, &repository, index_of(&["maxGroups"]), |index| {
            written = true;
            assert!(state.inner.try_lock().is_ok());
            assert!(state.indexes.try_lock().is_ok());
            storage::put_index(dir.path(), "r", index)
        })
        .unwrap();
        assert!(written);
        assert_eq!(state.indexes.locked()["r"].entries.len(), 1);
        assert_eq!(storage::index_status(dir.path()).unwrap()[0].1.entries, 1);
    }
    #[test]
    fn a_rescan_that_finds_the_same_terms_keeps_the_index_and_records_only_the_time() {
        let dir = tempfile::tempdir().unwrap();
        let (state, repository) = with_repository(dir.path(), "/work/app");
        let save = |index: &index::Index| storage::put_index(dir.path(), "r", index);
        store_index(&state, &repository, index_of(&["maxGroups"]), save).unwrap();
        let first = state.indexes.locked()["r"].clone();
        storage::open(dir.path())
            .unwrap()
            .execute("UPDATE indexes SET refreshed=5", [])
            .unwrap();
        store_index(&state, &repository, index_of(&["maxGroups"]), |_| {
            panic!("an unchanged index is not written again")
        })
        .unwrap();
        assert!(Arc::ptr_eq(&first, &state.indexes.locked()["r"]));
        assert!(storage::index_status(dir.path()).unwrap()[0].2 > 5);
        // A changed index replaces it.
        store_index(&state, &repository, index_of(&["maxGroups", "podGC"]), save).unwrap();
        assert_eq!(state.indexes.locked()["r"].entries.len(), 2);
        assert_eq!(storage::index_status(dir.path()).unwrap()[0].1.entries, 2);
    }
    #[test]
    fn the_index_of_a_repository_removed_or_changed_during_its_scan_is_not_stored() {
        let dir = tempfile::tempdir().unwrap();
        let (state, repository) = with_repository(dir.path(), "/work/app");
        let unwritten = |_: &index::Index| -> Result<(), String> { panic!("not written") };
        state.inner.locked().settings.repositories[0].exclusions = vec!["docs".into()];
        store_index(&state, &repository, index_of(&["maxGroups"]), unwritten).unwrap();
        state.inner.locked().settings.repositories.clear();
        store_index(&state, &repository, index_of(&["maxGroups"]), unwritten).unwrap();
        assert!(state.indexes.locked().is_empty());
    }
    /// A desktop with a focused field that runs `on_copy` when the text is copied.
    struct Field<F: FnMut()> {
        on_copy: F,
        copies: usize,
        pastes: usize,
    }
    impl<F: FnMut()> Desktop for Field<F> {
        type Focus = u8;
        fn focus(&mut self) -> Option<u8> {
            Some(1)
        }
        fn copy(&mut self, _: &str) -> Result<(), String> {
            self.copies += 1;
            (self.on_copy)();
            Ok(())
        }
        fn paste(&mut self) -> Result<(), String> {
            self.pastes += 1;
            Ok(())
        }
    }
    /// App state that is preparing the result of a recording, and that recording.
    fn preparing(dir: &std::path::Path) -> (AppState, u64) {
        let state = profiled(dir);
        let generation = {
            let mut inner = state.inner.locked();
            inner.settings.keep_history = true;
            inner.retry = Some((
                Arc::new(audio::Captured { samples: vec![] }),
                Snapshot::default(),
            ));
            let generation = inner.session.start().unwrap();
            inner.session.finish();
            generation
        };
        (state, generation)
    }
    fn deliver_with(state: &AppState, generation: u64, on_copy: impl FnMut()) -> (usize, usize) {
        let mut desktop = Field {
            on_copy,
            copies: 0,
            pastes: 0,
        };
        deliver_result(
            state,
            generation,
            core::prepare("hello world", &Snapshot::default()),
            &mut Stopwatch::start(Instant::now()),
            &mut desktop,
        );
        (desktop.copies, desktop.pastes)
    }
    #[test]
    fn the_result_is_delivered_without_the_lock_the_interface_waits_on() {
        let dir = tempfile::tempdir().unwrap();
        let (state, generation) = preparing(dir.path());
        let delivered = deliver_with(&state, generation, || {
            let inner = state.inner.try_lock().expect("the lock is free");
            // The interface still shows the result as being prepared.
            assert_eq!(inner.session.phase, Phase::Processing);
        });
        assert_eq!(delivered, (1, 1));
        let inner = state.inner.locked();
        assert_eq!(inner.session.phase, Phase::Idle);
        let result = inner.result.as_ref().unwrap();
        assert_eq!(result.text, "hello world");
        assert!(result.status.contains("paste requested"));
        assert!(inner.retry.is_none() && inner.indicator_notice.is_none());
        assert_eq!(history::page(dir.path(), "", 0, 10).unwrap().total, 1);
        assert_eq!(
            inner.history_id,
            Some(history::revision(dir.path()).unwrap())
        );
    }
    #[test]
    fn a_result_cancelled_while_it_was_delivered_is_still_the_current_result() {
        let dir = tempfile::tempdir().unwrap();
        let (state, generation) = preparing(dir.path());
        deliver_with(&state, generation, || state.inner.locked().session.cancel());
        let inner = state.inner.locked();
        assert_eq!(inner.session.phase, Phase::Idle);
        assert_eq!(inner.result.as_ref().unwrap().text, "hello world");
        assert!(inner.history_id.is_some());
    }
    #[test]
    fn a_result_cancelled_twice_while_it_was_delivered_is_still_the_current_result() {
        let dir = tempfile::tempdir().unwrap();
        let (state, generation) = preparing(dir.path());
        deliver_with(&state, generation, || {
            let mut inner = state.inner.locked();
            inner.session.cancel();
            inner.session.cancel();
        });
        let inner = state.inner.locked();
        assert_eq!(inner.result.as_ref().unwrap().text, "hello world");
        assert!(inner.history_id.is_some());
    }
    #[test]
    fn a_result_delivered_after_the_next_recording_began_does_not_replace_its_state() {
        let dir = tempfile::tempdir().unwrap();
        let (state, generation) = preparing(dir.path());
        deliver_with(&state, generation, || {
            let mut inner = state.inner.locked();
            inner.session.cancel();
            inner.session.start().unwrap();
            inner.retry = Some((
                Arc::new(audio::Captured { samples: vec![1.0] }),
                Snapshot::default(),
            ));
        });
        let inner = state.inner.locked();
        assert_eq!(inner.session.phase, Phase::Recording);
        assert!(inner.result.is_none() && inner.retry.is_some());
    }
    #[test]
    fn a_result_delivered_after_a_later_recording_finished_does_not_replace_its_result() {
        let dir = tempfile::tempdir().unwrap();
        let (state, generation) = preparing(dir.path());
        deliver_with(&state, generation, || {
            let mut inner = state.inner.locked();
            inner.session.cancel();
            let next = inner.session.start().unwrap();
            inner.session.finish();
            assert!(inner.session.complete(next));
            inner.result = Some(core::prepare("the later one", &Snapshot::default()));
            inner.history_id = Some(41);
        });
        let inner = state.inner.locked();
        assert_eq!(inner.result.as_ref().unwrap().text, "the later one");
        assert_eq!(inner.history_id, Some(41));
        assert_eq!(history::page(dir.path(), "", 0, 10).unwrap().total, 0);
        drop(inner);
        // The same holds when the later recording was cancelled.
        let (state, generation) = preparing(dir.path());
        deliver_with(&state, generation, || {
            let mut inner = state.inner.locked();
            inner.session.cancel();
            inner.session.start().unwrap();
            inner.session.cancel();
        });
        assert!(state.inner.locked().result.is_none());
    }
    #[test]
    fn history_turned_off_after_a_cancel_during_delivery_saves_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (state, generation) = preparing(dir.path());
        deliver_with(&state, generation, || {
            let mut inner = state.inner.locked();
            inner.session.cancel();
            inner.settings.keep_history = false;
        });
        let inner = state.inner.locked();
        assert_eq!(inner.result.as_ref().unwrap().text, "hello world");
        assert_eq!(inner.history_id, None);
        assert_eq!(history::page(dir.path(), "", 0, 10).unwrap().total, 0);
    }
    #[test]
    fn a_recording_cancelled_before_delivery_delivers_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let (state, generation) = preparing(dir.path());
        state.inner.locked().session.cancel();
        assert_eq!(deliver_with(&state, generation, || ()), (0, 0));
        assert!(state.inner.locked().result.is_none());
        assert_eq!(history::page(dir.path(), "", 0, 10).unwrap().total, 0);
    }
    #[test]
    fn choosing_a_profile_between_recordings_saves_it_as_active() {
        let dir = tempfile::tempdir().unwrap();
        let state = profiled(dir.path());
        switch_profile(&state, "quick").unwrap();
        assert_eq!(state.inner.locked().settings.active_profile, "quick");
        assert_eq!(storage::load(dir.path()).unwrap().active_profile, "quick");
        assert!(switch_profile(&state, "missing").is_err());
    }
    /// Saves `settings` made from `before`, as the window does.
    fn save_over(state: &AppState, before: &Settings, settings: Settings) -> Result<(), String> {
        // The window sends back the JSON that it received.
        let before = serde_json::from_value(serde_json::to_value(before).unwrap()).unwrap();
        store_settings(state, &before, settings, |_, _, save| save()).map(|_| ())
    }
    #[test]
    fn a_save_cannot_turn_computer_use_on_or_take_its_shortcut() {
        let dir = tempfile::tempdir().unwrap();
        let state = profiled(dir.path());
        let before = state.inner.locked().settings.clone();
        let mut wanted = before.clone();
        wanted.computer_use.enabled = true;
        wanted.computer_use.shortcut = "F5".into();
        wanted.computer_use.access = crate::computer::safety::Access::Blocked;
        save_over(&state, &before, wanted.clone()).unwrap();
        let stored = storage::load(dir.path()).unwrap().computer_use;
        assert_eq!(
            stored,
            crate::computer::ComputerUse {
                access: crate::computer::safety::Access::Blocked,
                ..Default::default()
            }
        );
        // A save cannot give dictation the shortcut of computer use.
        state.inner.locked().settings.computer_use.enabled = true;
        let before = state.inner.locked().settings.clone();
        let mut wanted = before.clone();
        wanted.hotkey = before.computer_use.shortcut.clone();
        assert!(save_over(&state, &before, wanted).is_err());
    }
    #[test]
    fn computer_use_registers_its_shortcut_only_while_it_is_on() {
        let dir = tempfile::tempdir().unwrap();
        let state = profiled(dir.path());
        let mut registry = crate::shortcuts::tests::Fake::default();
        let id = |value: &str| value.parse::<Shortcut>().unwrap().id();
        let dictation = state.inner.locked().settings.hotkey.clone();
        registry.keys.insert(id(&dictation));
        let mut change = |edit: &dyn Fn(&mut crate::computer::ComputerUse)| {
            let edit = |settings: &mut Settings| edit(&mut settings.computer_use);
            let result = move_shortcut(&state, &mut registry, edit, |s| s.computer_use.key());
            let mut keys: Vec<_> = registry.keys.iter().copied().collect();
            keys.sort_unstable();
            (result, keys)
        };
        let keys = |values: &[&str]| {
            let mut ids: Vec<_> = values.iter().map(|value| id(value)).collect();
            ids.sort_unstable();
            ids
        };
        let off = keys(&[&dictation]);
        assert_eq!(change(&|c| c.shortcut = "F6".into()), (Ok(()), off.clone()));
        assert_eq!(
            change(&|c| c.enabled = true),
            (Ok(()), keys(&[&dictation, "F6"]))
        );
        assert_eq!(
            change(&|c| c.shortcut = "F7".into()),
            (Ok(()), keys(&[&dictation, "F7"]))
        );
        let (shared, registered) = change(&|c| c.shortcut = dictation.clone());
        assert!(shared.is_err());
        assert_eq!(registered, keys(&[&dictation, "F7"]));
        assert_eq!(change(&|c| c.enabled = false), (Ok(()), off));
        let stored = storage::load(dir.path()).unwrap().computer_use;
        assert_eq!((stored.enabled, &*stored.shortcut), (false, "F7"));
    }
    #[test]
    fn a_new_shortcut_resumes_the_other_one_that_waited() {
        let dir = tempfile::tempdir().unwrap();
        let state = profiled(dir.path());
        let mut registry = crate::shortcuts::tests::Fake::default();
        let key = |value: &str| value.parse::<Shortcut>().unwrap();
        let (old, computer) = {
            let mut inner = state.inner.locked();
            inner.settings.computer_use.enabled = true;
            let old = key(&inner.settings.hotkey);
            let computer = key(&inner.settings.computer_use.shortcut);
            inner.capturing_shortcut = true;
            inner.paused_shortcuts = vec![old, computer];
            (old, computer)
        };
        let edit = |settings: &mut Settings| settings.hotkey = "F8".into();
        move_shortcut(&state, &mut registry, edit, |s| Some(&s.hotkey)).unwrap();
        assert!(registry.keys.contains(&computer.id()));
        assert!(registry.keys.contains(&key("F8").id()));
        assert!(!registry.keys.contains(&old.id()));
        assert!(!state.inner.locked().capturing_shortcut);
    }
    #[test]
    fn a_save_made_from_settings_that_changed_meanwhile_is_refused() {
        let dir = tempfile::tempdir().unwrap();
        let state = profiled(dir.path());
        let before = state.inner.locked().settings.clone();
        let wanted = Settings {
            auto_paste: false,
            ..before.clone()
        };
        switch_profile(&state, "quick").unwrap();
        assert_eq!(
            save_over(&state, &before, wanted.clone()).unwrap_err(),
            "The settings changed during the save. Save again."
        );
        let stored = storage::load(dir.path()).unwrap();
        assert_eq!(
            (&*stored.active_profile, stored.auto_paste),
            ("quick", true)
        );
        let switched = state.inner.locked().settings.clone();
        save_over(&state, &switched, wanted).unwrap();
        assert!(!storage::load(dir.path()).unwrap().auto_paste);
    }
    #[test]
    fn removing_a_repository_keeps_its_mappings() {
        let dir = tempfile::tempdir().unwrap();
        let state = profiled(dir.path());
        let mut before = state.inner.locked().settings.clone();
        before.repositories = vec![storage::Repository {
            id: "conch".into(),
            root: dir.path().into(),
            exclusions: vec![],
        }];
        before.mappings = vec![core::Mapping {
            phrase: "use effect".into(),
            replacement: "useEffect".into(),
            repository: Some("conch".into()),
            enabled: true,
        }];
        state.inner.locked().settings = before.clone();
        let mut removed = before.clone();
        removed.repositories.clear();
        save_over(&state, &before, removed).unwrap();
        assert_eq!(storage::load(dir.path()).unwrap().mappings, before.mappings);
    }
    #[test]
    fn a_profile_cannot_change_while_the_result_is_prepared() {
        let dir = tempfile::tempdir().unwrap();
        let state = profiled(dir.path());
        {
            let mut inner = state.inner.locked();
            inner.session.start().unwrap();
            inner.session.finish();
        }
        assert!(switch_profile(&state, "quick").is_err());
        assert_eq!(state.inner.locked().settings.active_profile, "default");
    }
    #[test]
    fn a_recording_switches_to_the_chosen_profile_once_its_model_is_installed() {
        let dir = tempfile::tempdir().unwrap();
        let state = profiled(dir.path());
        let transcriber = Transcriber::start(|| (), |_, _| Ok(String::new()));
        {
            let mut inner = state.inner.locked();
            inner.session.start().unwrap();
            inner.live = Some(Live {
                snapshot: storage::snapshot(&inner.settings, &storage::Indexes::new()),
                switcher: transcriber.switcher(),
            });
        }
        let error = switch_profile(&state, "quick").unwrap_err();
        assert_eq!(error, "Download the recognition model of Quick first");
        assert_eq!(state.inner.locked().settings.active_profile, "default");
        let tiny = inference::recognizer("tiny.en").unwrap();
        std::fs::write(dir.path().join(tiny.name), b"x").unwrap();
        std::fs::write(dir.path().join(inference::VAD.name), b"x").unwrap();
        switch_profile(&state, "quick").unwrap();
        let inner = state.inner.locked();
        assert_eq!(inner.settings.active_profile, "quick");
        assert_eq!(inner.live.as_ref().unwrap().snapshot.recognizer, "tiny.en");
        drop(inner);
        assert!(transcriber.finish().is_ok());
    }
}

import { PasteAccess } from "./PasteAccess";
import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Setup, ShortcutRecorder, shortcutLabel } from "./Setup";
import { History } from "./History";
import { Logs } from "./Logs";
import { Mappings } from "./Mappings";
import { Profiles, profileSummary } from "./Profiles";
import { Repositories } from "./Repositories";
import { Mic, Stop } from "./icons";
import { Updates } from "./Updates";
import { Banner, Row, Toggle } from "./ui";
import {
  activeProfile,
  folderName,
  withActive,
  withProfile,
  withRepositories,
} from "./types";
import { modelForLanguage, voiceDetection } from "./models";
import type { Cleanup, Mapping, Settings, View } from "./types";

const TABS = [
  "Dictation",
  "Profiles",
  "Mappings",
  "Repositories",
  "Settings",
  "History",
  "Logs",
];

/** How often the window asks the backend for the view, in milliseconds. */
const POLL = 700;
/** How often it asks while it is hidden. */
const HIDDEN_POLL = 5000;

/** Records a failed command in the log, so the error banner's link to Logs has an entry to show. */
function noted(error: unknown) {
  const message = String(error);
  invoke("logs_note", { message }).catch(() => undefined);
  return message;
}
/** Whether an API key is saved for `destination`, or null when the store cannot say. */
const credentialSaved = (destination: string) =>
  invoke<boolean>("credential_saved", { destination }).catch(() => null);

export default function App() {
  const [view, setView] = useState<View>();
  const [draft, setDraft] = useState<Settings>();
  const [tab, setTab] = useState("Dictation");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [text, setText] = useState("");
  const [dirty, setDirty] = useState(false);
  const [percent, setPercent] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);
  const [microphones, setMicrophones] = useState<string[]>();
  const captureShortcut = useCallback(async (active: boolean) => {
    try {
      await invoke("shortcut_capture", { active });
    } catch (error) {
      setError(noted(error));
      throw error;
    }
  }, []);
  // Whether the last refresh failed, so a failure that repeats on every poll is logged once.
  const refreshFailed = useRef(false);
  // The saved active profile at the last refresh, so a switch from the menu bar or the
  // recording indicator reaches the draft without discarding its other edits.
  const savedActive = useRef<string | null>(null);
  // The view on screen as JSON, so a poll that returns the same view renders nothing.
  const shownView = useRef("");
  const showView = useCallback((v: View) => {
    const serialized = JSON.stringify(v);
    if (serialized === shownView.current) return;
    shownView.current = serialized;
    setView(v);
  }, []);
  const reload = useCallback(async () => {
    try {
      const v = await invoke<View>("view");
      refreshFailed.current = false;
      showView(v);
      const first = savedActive.current === null;
      const switched =
        !first && savedActive.current !== v.settings.active_profile;
      savedActive.current = v.settings.active_profile;
      if (first || switched)
        setDraft((d) =>
          d && switched
            ? { ...d, active_profile: v.settings.active_profile }
            : (d ?? v.settings),
        );
    } catch (e) {
      setError(refreshFailed.current ? String(e) : noted(e));
      refreshFailed.current = true;
    }
  }, [showView]);
  useEffect(() => {
    void reload();
    // A hidden window shows nothing, so it asks rarely. The backend still reads the
    // permissions on each request and logs a change within HIDDEN_POLL.
    let last = Date.now();
    const timer = window.setInterval(() => {
      if (document.hidden && Date.now() - last < HIDDEN_POLL) return;
      last = Date.now();
      void reload();
    }, POLL);
    const shown = () => {
      if (document.hidden) return;
      last = Date.now();
      void reload();
    };
    document.addEventListener("visibilitychange", shown);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", shown);
    };
  }, [reload]);
  useEffect(() => {
    if (!dirty) setText(view?.result?.text ?? "");
  }, [view?.result?.text, dirty]);
  useEffect(() => {
    if (tab !== "Settings") return;
    invoke<string[]>("microphones")
      .then((names) => setMicrophones(Array.isArray(names) ? names : []))
      .catch(() => setMicrophones([]));
  }, [tab]);
  useEffect(() => {
    const unlisten = listen<[number, number]>("model-progress", (e) =>
      setPercent(Math.round((e.payload[0] / e.payload[1]) * 100)),
    );
    // Edit Profiles... in the menu bar menu opens the Profiles page.
    const opened = listen<string>("open-tab", (e) => {
      if (TABS.includes(e.payload)) setTab(e.payload);
    });
    return () => {
      void unlisten.then((f) => f());
      void opened.then((f) => f());
    };
  }, []);
  /** Adds mappings the backend saved on its own, so the draft neither hides them nor deletes them on the next save. */
  async function adoptSavedMappings() {
    const saved = (await invoke<View>("view")).settings.mappings;
    const same = (a: Mapping, b: Mapping) =>
      a.phrase === b.phrase &&
      a.replacement === b.replacement &&
      a.repository === b.repository;
    setDraft(
      (d) =>
        d && {
          ...d,
          mappings: [
            ...d.mappings,
            ...saved.filter((m) => !d.mappings.some((x) => same(x, m))),
          ],
        },
    );
  }
  async function command(name: string, args?: Record<string, unknown>) {
    setError("");
    setNotice("");
    try {
      await invoke(name, args);
      await reload();
      if (name === "accept_always") await adoptSavedMappings();
      if (name === "repair_accessibility")
        setNotice(
          "Conch's old Accessibility entry was removed. Enable the installed copy in System Settings, then return here.",
        );
      return true;
    } catch (e) {
      setError(noted(e));
      return false;
    }
  }
  async function save(next = draft, contextOnly = false) {
    if (!next) return;
    if (await command("save_settings", { settings: next })) {
      const v = await invoke<View>("view");
      setDraft((current) =>
        contextOnly && current
          ? withActive(
              { ...current, active_profile: v.settings.active_profile },
              {
                repositories: activeProfile(v.settings).repositories,
              },
            )
          : v.settings,
      );
      showView(v);
      setNotice("Settings saved");
    }
  }
  async function downloadModel(id: string) {
    setDownloadingId(id);
    setPercent(null);
    try {
      await command("download", { id });
    } finally {
      setDownloadingId(null);
      setPercent(null);
    }
  }
  /**
   * Saves `patch` to the saved active profile alone, so unsaved edits elsewhere stay in
   * the draft. The draft changes the same profile, even when it makes another one active.
   */
  async function saveActive(patch: Parameters<typeof withActive>[1]) {
    if (!view) return;
    const id = activeProfile(view.settings).id;
    if (
      await command("save_settings", {
        settings: withProfile(view.settings, id, patch),
      })
    )
      setDraft((current) => {
        const draftProfile = current?.profiles.find((p) => p.id === id);
        if (!current || !draftProfile) return current;
        // The draft can hold an unsaved language that the saved model lacks.
        const language = patch.language ?? draftProfile.language;
        return withProfile(current, id, {
          ...patch,
          recognizer: modelForLanguage(
            view.models,
            language,
            patch.recognizer ?? draftProfile.recognizer,
          ),
        });
      });
  }
  const chooseRecognizer = (id: string) => saveActive({ recognizer: id });
  /** Saves the language and the model offered for it. */
  const chooseLanguage = (code: string) =>
    view &&
    saveActive({
      language: code,
      recognizer: modelForLanguage(
        view.models,
        code,
        activeProfile(view.settings).recognizer,
      ),
    });
  /** Makes a profile active at once. A recording in progress switches to it. */
  async function chooseProfile(id: string) {
    if (await command("choose_profile", { id }))
      setDraft((current) => current && { ...current, active_profile: id });
  }
  async function chooseRepository() {
    try {
      const path = await invoke<string | null>("choose_repository");
      if (path)
        setDraft((current) =>
          current
            ? withRepositories(current, [
                ...current.repositories,
                { id: crypto.randomUUID(), root: path, exclusions: [] },
              ])
            : current,
        );
    } catch (e) {
      setError(noted(e));
    }
  }
  async function saveEdit() {
    if (!dirty) return true;
    if (await command("edit", { text })) {
      setDirty(false);
      return true;
    }
    return false;
  }
  if (!view || !draft)
    return (
      <main className="page">
        <h1>Conch</h1>
        <p>{error || "Loading local settings..."}</p>
      </main>
    );
  const installed = (id: string) =>
    view.models.some((model) => model.id === id && model.ready);
  const vad = voiceDetection(view.models);
  // A recognizer runs with the voice detection model, so both must be on disk.
  // The S1-mini cleanup model needs nothing else.
  const recognizerReady = (id: string) =>
    installed(id) &&
    (view.models.find((m) => m.id === id)?.engine === "llama" ||
      installed(vad.id));
  const profile = activeProfile(view.settings);
  const modelInstalled = recognizerReady(profile.recognizer);
  const downloadBusy = downloadingId !== null || view.downloading;
  const microphoneReady =
    view.platform !== "macos" || view.microphone === "granted";
  const needsSetup =
    !modelInstalled ||
    (view.platform === "macos" &&
      ((view.settings.auto_paste && !view.accessibility) ||
        view.microphone !== "granted"));
  const canRecord = modelInstalled && microphoneReady;
  const showWorkspace = canRecord || !!view.result;
  const hasChanges = JSON.stringify(draft) !== JSON.stringify(view.settings);
  const cleanup = draft.cleanup;
  // Hesitation tokens are kept per language; Settings edits the list of the active profile's.
  const draftLanguage = activeProfile(draft).language;
  const autoDetect = draftLanguage === "auto";
  const languageName = autoDetect
    ? "Auto-detect"
    : (view.languages.find((language) => language.code === draftLanguage)
        ?.name ?? draftLanguage);
  const updateCleanup = (patch: Partial<Cleanup>) =>
    setDraft({ ...draft, cleanup: { ...cleanup, ...patch } });
  const repositoryName = (id: string) => {
    const found = view.settings.repositories.find((r) => r.id === id);
    return found ? folderName(found.root) : id;
  };
  const recording = view.phase === "recording";
  const processing = view.phase === "processing";
  const hotkey = (
    <kbd>{shortcutLabel(view.settings.hotkey, view.platform === "macos")}</kbd>
  );
  const toggleMode = view.settings.activation === "toggle";
  const heroTitle = recording
    ? "Listening"
    : processing
      ? "Preparing your result"
      : canRecord
        ? "Ready when you are"
        : "Finish setup to start";
  const heroHint = recording ? (
    toggleMode ? (
      <>Press the shortcut again, or click to stop.</>
    ) : (
      <>Release the shortcut to finish, or click to stop.</>
    )
  ) : processing ? (
    <>Applying mappings and cleanup.</>
  ) : !canRecord ? null : !view.shortcuts_available ? (
    <>Click the button to record.</>
  ) : toggleMode ? (
    <>
      Press {hotkey} in any app to start and again to finish, or click the
      button.
    </>
  ) : (
    <>Hold {hotkey} in any app, or click the button.</>
  );
  const contextChips = (
    <div className="chips" aria-label="Repository context">
      <small>Context</small>
      {view.settings.repositories.map((r) => {
        const on = profile.repositories.includes(r.id);
        return (
          <label
            className={`chip${on ? " on" : ""}`}
            key={r.id}
            title={`Changes here update the ${profile.name} profile.`}
          >
            <input
              type="checkbox"
              checked={on}
              disabled={view.phase !== "idle"}
              onChange={(e) =>
                void save(
                  withActive(view.settings, {
                    repositories: e.target.checked
                      ? [...profile.repositories, r.id]
                      : profile.repositories.filter((id) => id !== r.id),
                  }),
                  true,
                )
              }
            />
            {folderName(r.root)}
          </label>
        );
      })}
      {view.settings.repositories.length === 0 && (
        <small>
          No repositories selected. Dictation and global mappings still work.
        </small>
      )}
    </div>
  );
  const statusLabel = recording
    ? "Recording"
    : processing
      ? "Working"
      : needsSetup
        ? "Setup needed"
        : "Ready";
  return (
    <div className="app">
      <header className="topbar">
        <div className="brand">
          <img src="/icon.svg" alt="" />
          <span>Conch</span>
        </div>
        <nav aria-label="Pages">
          {TABS.map((name) => (
            <button
              key={name}
              className={tab === name ? "active" : ""}
              aria-current={tab === name ? "page" : undefined}
              onClick={() => setTab(name)}
            >
              {name}
            </button>
          ))}
        </nav>
        <div className="state" role="status" aria-label="Conch status">
          <span
            className={`light ${view.phase}${needsSetup ? " setup" : ""}`}
          />
          {statusLabel}
        </div>
      </header>
      <main className="page">
        {(error || view.error) && (
          <Banner
            kind="error"
            onDismiss={() => {
              if (error) setError("");
              else
                invoke("dismiss_error", { message: view.error })
                  .then(reload)
                  .catch((e) => setError(noted(e)));
            }}
          >
            {error || view.error}{" "}
            <button
              className="link"
              style={{ color: "inherit" }}
              onClick={() => setTab("Logs")}
            >
              View logs
            </button>
          </Banner>
        )}
        {notice && (
          <Banner kind="notice" onDismiss={() => setNotice("")}>
            {notice}
          </Banner>
        )}
        {tab === "Dictation" && (
          <>
            {needsSetup && (
              <Setup
                models={view.models}
                languages={view.languages}
                language={profile.language}
                onLanguage={(code) => void chooseLanguage(code)}
                mac={view.platform === "macos"}
                installed={modelInstalled}
                recognizer={profile.recognizer}
                onRecognizer={(id) => void chooseRecognizer(id)}
                ready={recognizerReady}
                voiceOnly={installed(profile.recognizer)}
                onDownload={() => void downloadModel(profile.recognizer)}
                downloading={downloadingId === profile.recognizer}
                otherDownload={downloadBusy}
                percent={percent}
                accessibility={view.accessibility || view.platform === "linux"}
                microphone={view.microphone}
                onPermission={() => void command("request_accessibility")}
                onRepair={() => command("repair_accessibility")}
                onRestart={() => void command("restart_for_accessibility")}
                installationPath={view.installation_path}
                busy={view.phase !== "idle" || view.downloading}
                onMicrophone={() => void command("request_microphone")}
                toggle={toggleMode}
                clipboardOnly={view.platform === "linux"}
                autoPaste={view.settings.auto_paste}
                hotkey={view.settings.hotkey}
                onSettings={() => setTab("Settings")}
              />
            )}
            <section className={`hero${canRecord ? "" : " idle"}`}>
              <button
                className={`record${recording ? " on" : ""}`}
                aria-label={recording ? "Finish recording" : "Start recording"}
                disabled={processing || !canRecord}
                onClick={async () => {
                  if (await saveEdit())
                    await command(recording ? "finish" : "start");
                }}
              >
                {recording ? <Stop /> : <Mic />}
              </button>
              <h2>{heroTitle}</h2>
              {heroHint && <p>{heroHint}</p>}
              {canRecord && view.phase === "idle" && (
                <p className="note">Recordings stop after 180 seconds.</p>
              )}
              {(view.phase !== "idle" || view.can_retry) && (
                <div className="actions">
                  {view.phase !== "idle" && (
                    <button
                      className="ghost"
                      onClick={() => void command("cancel")}
                    >
                      Cancel
                    </button>
                  )}
                  {view.phase === "idle" && view.can_retry && (
                    <button
                      className="ghost"
                      onClick={() => void command("retry")}
                    >
                      Retry failed recording
                    </button>
                  )}
                </div>
              )}
            </section>
            {view.settings.profiles.length > 1 && (
              <section className="card profilebar">
                <div className="card-head">
                  <h2>Profile</h2>
                  <button className="link" onClick={() => setTab("Profiles")}>
                    Edit profiles
                  </button>
                </div>
                <div
                  className="segmented"
                  role="radiogroup"
                  aria-label="Profile"
                >
                  {view.settings.profiles.map((p) => (
                    <button
                      key={p.id}
                      role="radio"
                      aria-checked={p.id === profile.id}
                      className={p.id === profile.id ? "on" : ""}
                      disabled={processing}
                      onClick={() => void chooseProfile(p.id)}
                    >
                      {p.name}
                    </button>
                  ))}
                </div>
                <p className="summary">
                  {profileSummary(profile, view.models)}
                </p>
                {contextChips}
              </section>
            )}
            {showWorkspace && (
              <>
                {view.settings.profiles.length === 1 && contextChips}
                <section className="card">
                  <div className="card-head">
                    <h2>Result</h2>
                    <div className="actions">
                      <button
                        className="ghost"
                        disabled={!view.result}
                        onClick={() => void command("copy", { raw: true })}
                      >
                        Copy raw transcript
                      </button>
                      <button
                        disabled={!view.result}
                        onClick={async () => {
                          if (await saveEdit())
                            await command("copy", { raw: false });
                        }}
                      >
                        Copy result
                      </button>
                    </div>
                  </div>
                  <textarea
                    aria-label="Editable result"
                    className="result"
                    disabled={view.phase !== "idle"}
                    value={text}
                    onChange={(e) => {
                      setText(e.target.value);
                      setDirty(true);
                    }}
                    onBlur={() => void saveEdit()}
                    placeholder="Your completed dictation appears here."
                  />
                  <p className="note">
                    {view.result?.status ||
                      "The initial result is copied automatically. Eligible focused inputs receive one paste."}{" "}
                    Review edits stay here until you copy them.{" "}
                    <button className="link" onClick={() => setTab("Logs")}>
                      Timing and details in Logs
                    </button>
                  </p>
                  {view.result && (
                    <details>
                      <summary>Raw transcript and cleanup comparison</summary>
                      <h3>Raw transcript</h3>
                      <pre>{view.result.raw}</pre>
                      <h3>Basic result</h3>
                      <pre>{view.result.basic}</pre>
                      <h3>Current result</h3>
                      <pre>{view.result.text}</pre>
                    </details>
                  )}
                </section>
              </>
            )}
            {!!view.result?.edits.length && (
              <section className="card">
                <h2>Accepted edits</h2>
                {view.result.edits.map((e, i) => (
                  <div className="candidate" key={i}>
                    <span>
                      <code>{e.original}</code> to <code>{e.replacement}</code>
                    </span>
                    <button
                      disabled={dirty || view.phase !== "idle"}
                      onClick={() => void command("undo", { index: i })}
                    >
                      Undo
                    </button>
                  </div>
                ))}
              </section>
            )}
            {!!view.result?.suggestions.length && (
              <section className="card">
                <h2>Review suggestions</h2>
                {view.result.suggestions.map((s, i) => (
                  <article className="suggestion" key={`${i}-${s.original}`}>
                    <p>
                      {s.conflict
                        ? "Mapping conflict"
                        : "Repository suggestion"}
                      : <code>{s.original}</code>
                    </p>
                    {s.candidates.map((c, j) => (
                      <div className="candidate" key={`${c.repository}-${j}`}>
                        <div>
                          <code>{c.text}</code>
                          <small>
                            {repositoryName(c.repository)} / {c.file}
                          </small>
                        </div>
                        <button
                          disabled={dirty || view.phase !== "idle"}
                          onClick={() =>
                            void command("accept", { index: i, candidate: j })
                          }
                        >
                          Accept
                        </button>
                        {!s.conflict && (
                          <button
                            disabled={dirty || view.phase !== "idle"}
                            onClick={() =>
                              void command("accept_always", {
                                index: i,
                                candidate: j,
                              })
                            }
                          >
                            Accept and always replace
                          </button>
                        )}
                      </div>
                    ))}
                    <button
                      className="ghost"
                      disabled={dirty || view.phase !== "idle"}
                      onClick={() => void command("reject", { index: i })}
                    >
                      Keep original
                    </button>
                  </article>
                ))}
              </section>
            )}
          </>
        )}
        {tab === "Logs" && <Logs revision={view.logs_revision} />}
        {tab === "History" && (
          <History
            enabled={view.settings.keep_history}
            revision={view.history_revision}
            onSettings={() => setTab("Settings")}
          />
        )}
        {tab === "Profiles" && (
          <Profiles
            settings={draft}
            onChange={setDraft}
            models={view.models}
            languages={view.languages}
            indexes={view.indexes}
            ready={recognizerReady}
            downloadingId={downloadingId}
            downloadBusy={downloadBusy}
            percent={percent}
            onDownload={(id) => void downloadModel(id)}
            anthropicModels={view.anthropic_models}
            credentialSaved={credentialSaved}
            onCredential={async (destination, secret) => {
              const saved = await command("credential", {
                destination,
                secret,
              });
              if (saved)
                setNotice(
                  secret === null
                    ? "Credential removed"
                    : "Credential saved in the platform store",
                );
              return saved;
            }}
          />
        )}
        {tab === "Repositories" && (
          <Repositories
            repositories={draft.repositories}
            indexes={view.indexes}
            refreshing={busy}
            onChange={(repositories) =>
              setDraft(withRepositories(draft, repositories))
            }
            onChoose={() => void chooseRepository()}
            onRefresh={async () => {
              setBusy(true);
              await command("refresh");
              setBusy(false);
            }}
          />
        )}
        {tab === "Mappings" && (
          <Mappings
            mappings={draft.mappings}
            repositories={draft.repositories}
            onChange={(mappings) => setDraft({ ...draft, mappings })}
          />
        )}
        {tab === "Settings" && (
          <>
            <h3 className="group">Recording</h3>
            <div className="card rows">
              <Row
                title="Shortcut"
                note="Works in any app. Click Change shortcut, then press a key or a key combination."
              >
                <ShortcutRecorder
                  value={draft.hotkey}
                  mac={view.platform === "macos"}
                  onCapture={captureShortcut}
                  onChange={async (hotkey) => {
                    if (await command("set_hotkey", { hotkey }))
                      setDraft((d) => d && { ...d, hotkey });
                  }}
                />
              </Row>
              {!view.shortcuts_available && (
                <p className="error">
                  Global shortcuts are unavailable on this desktop. Use the
                  recording controls.
                </p>
              )}
              <Row title="Activation">
                <select
                  aria-label="Activation"
                  value={draft.activation}
                  onChange={(e) =>
                    setDraft({ ...draft, activation: e.target.value })
                  }
                >
                  <option value="push">Push-to-talk</option>
                  <option value="toggle">Toggle recording</option>
                </select>
              </Row>
              <Row
                title="Microphone"
                note={
                  draft.microphone === ""
                    ? "Follows the input your system uses, including when you switch it."
                    : microphones && !microphones.includes(draft.microphone)
                      ? `${draft.microphone} is not connected. Conch uses the system input until it returns.`
                      : "Always uses this device. If it is unplugged, Conch uses the system input."
                }
              >
                <select
                  aria-label="Microphone"
                  value={draft.microphone}
                  onChange={(e) =>
                    setDraft({ ...draft, microphone: e.target.value })
                  }
                >
                  <option value="">System default</option>
                  {[
                    ...(microphones ?? []),
                    ...(draft.microphone !== "" &&
                    !(microphones ?? []).includes(draft.microphone)
                      ? [draft.microphone]
                      : []),
                  ].map((name) => (
                    <option key={name} value={name}>
                      {name}
                    </option>
                  ))}
                </select>
              </Row>
              <Row
                title="Automatic paste"
                note={
                  draft.auto_paste
                    ? "Conch pastes the result into the focused text field and also copies it."
                    : "Conch only copies the result to the clipboard. Paste it yourself."
                }
              >
                <Toggle
                  label="Automatic paste"
                  checked={draft.auto_paste}
                  onChange={(auto_paste) => setDraft({ ...draft, auto_paste })}
                />
              </Row>
              <Row
                title="Floating indicator"
                note="Show a floating recording indicator over other apps."
              >
                <Toggle
                  label="Floating indicator"
                  checked={draft.show_overlay}
                  onChange={(show_overlay) =>
                    setDraft({ ...draft, show_overlay })
                  }
                />
              </Row>
            </div>
            <h3 className="group">Updates</h3>
            <div className="card rows">
              <Row
                title="Automatic checks"
                note="Look for a new release shortly after launch and then daily."
              >
                <Toggle
                  label="Check for updates automatically"
                  checked={draft.check_updates}
                  onChange={(check_updates) =>
                    setDraft({ ...draft, check_updates })
                  }
                />
              </Row>
              <Updates
                version={view.version}
                update={view.update}
                busy={view.phase !== "idle"}
                onCheck={() => void command("check_update")}
                onInstall={() => void command("install_update")}
              />
            </div>
            <h3 className="group">Access</h3>
            <div className="card rows">
              <Row
                title="Microphone"
                note={
                  view.microphone === "system"
                    ? "Your system manages microphone access. Check its privacy settings if recording fails."
                    : view.microphone === "granted"
                      ? "Ready to record"
                      : view.microphone === "denied"
                        ? "Permission denied"
                        : "Not checked yet"
                }
              >
                {view.platform === "macos" && view.microphone !== "granted" && (
                  <button onClick={() => void command("request_microphone")}>
                    Check microphone access
                  </button>
                )}
              </Row>
              <div className="row stack">
                <div className="row-text">
                  <b>Paste permission</b>
                </div>
                {view.platform === "macos" ? (
                  <PasteAccess
                    granted={view.accessibility}
                    path={view.installation_path}
                    busy={view.phase !== "idle" || view.downloading}
                    onOpen={() => void command("request_accessibility")}
                    onRepair={() => command("repair_accessibility")}
                    onRestart={() => void command("restart_for_accessibility")}
                  />
                ) : (
                  <p>
                    {view.platform === "linux"
                      ? "Conch copies the result; paste manually into the receiving app."
                      : "Windows UI Automation checks eligible editable controls."}
                  </p>
                )}
                <p className="note">
                  {view.platform === "macos"
                    ? "After enabling Conch, return here to check the status. Local app updates can require removing and re-adding Conch in Accessibility settings."
                    : "Windows, X11, and Wayland behavior requires platform validation."}
                </p>
              </div>
            </div>
            <h3 className="group">History</h3>
            <div className="card rows">
              <Row
                title="Keep history"
                note={
                  draft.keep_history
                    ? "Conch saves each delivered result and its raw transcript on this device, up to 500. The History page lists them."
                    : "Conch keeps only the latest result, in memory. Turn this on to save each delivered result on this device."
                }
              >
                <Toggle
                  label="Keep history of results"
                  checked={draft.keep_history}
                  onChange={(keep_history) =>
                    setDraft({ ...draft, keep_history })
                  }
                />
              </Row>
            </div>
            <h3 className="group">Transcript cleanup</h3>
            <div className="card rows">
              <Row
                title="Hesitation tokens"
                note={
                  autoDetect
                    ? "Auto-detect removes none, because hesitation words differ by language. Choose a language to edit its list."
                    : `Comma separated. Leave blank to remove nothing. This list applies to ${languageName} only.`
                }
              >
                <input
                  aria-label="Hesitation tokens"
                  disabled={autoDetect}
                  value={
                    autoDetect
                      ? ""
                      : (cleanup.fillers[draftLanguage] ?? []).join(",")
                  }
                  onChange={(e) =>
                    updateCleanup({
                      fillers: {
                        ...cleanup.fillers,
                        [draftLanguage]: e.target.value.split(","),
                      },
                    })
                  }
                />
              </Row>
              <Row
                title="Excluded literal terms"
                note="Comma separated. Conch keeps these exactly as dictated."
              >
                <input
                  aria-label="Excluded literal terms"
                  value={cleanup.excluded.join(",")}
                  onChange={(e) =>
                    updateCleanup({ excluded: e.target.value.split(",") })
                  }
                />
              </Row>
            </div>
            <p className="note">
              Core dictation works offline after a model download.
            </p>
            <details>
              <summary>Licenses and acknowledgments</summary>
              <p className="note">
                whisper.cpp, llama.cpp, and the Whisper models converted from
                OpenAI's weights use the MIT license. S1-mini by Superwhisper
                uses Apache 2.0 with an additional naming condition. Model
                LICENSE and NOTICE files ship with Conch.
              </p>
            </details>
          </>
        )}
        {hasChanges && (
          <footer className="savebar">
            <span>Unsaved changes</span>
            <button
              className="ghost"
              onClick={() => setDraft(structuredClone(view.settings))}
            >
              Discard changes
            </button>
            <button
              className="primary"
              disabled={view.phase !== "idle"}
              onClick={() => void save()}
            >
              Save changes
            </button>
          </footer>
        )}
      </main>
    </div>
  );
}

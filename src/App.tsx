import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Dictation } from "./Dictation";
import { History } from "./History";
import { Profiles } from "./Profiles";
import { SettingsPage, type SettingsTab } from "./SettingsPage";
import { Setup } from "./Setup";
import { Vocabulary, type VocabularyTab } from "./Vocabulary";
import { Back, Book, Clock, Sliders, Waves } from "./icons";
import { Banner, PageHead } from "./ui";
import {
  activeProfile,
  withActive,
  withProfile,
  withRepositories,
} from "./types";
import { modelForLanguage, voiceDetection } from "./models";
import type { Mapping, Settings, View } from "./types";

type Page = "Dictation" | "Profiles" | "Vocabulary" | "History" | "Settings";
/** The pages in the sidebar. Profiles opens from Dictation. */
const PAGES = [
  ["Dictation", Waves],
  ["Vocabulary", Book],
  ["History", Clock],
] as const;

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
export default function App() {
  const [view, setView] = useState<View>();
  const [draft, setDraft] = useState<Settings>();
  const [page, setPage] = useState<Page>("Dictation");
  // Whether Back to Dictation opened the page, so focus returns to the link that left it.
  const [returned, setReturned] = useState(false);
  const [vocabularyTab, setVocabularyTab] = useState<VocabularyTab>("Mappings");
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("Recording");
  const [error, setError] = useState("");
  const [notice, setNotice] = useState("");
  const [text, setText] = useState("");
  const [dirty, setDirty] = useState(false);
  const [percent, setPercent] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);
  const main = useRef<HTMLElement>(null);
  // A small window scrolls the whole page, so the next page must not open part way down.
  useLayoutEffect(() => {
    if (main.current) main.current.scrollTop = 0;
  }, [page, vocabularyTab, settingsTab]);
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
    const unlisten = listen<[number, number]>("model-progress", (e) =>
      setPercent(Math.round((e.payload[0] / e.payload[1]) * 100)),
    );
    // Edit Profiles... in the menu bar menu opens the Profiles page.
    const opened = listen<string>("open-tab", (e) => {
      if (e.payload === "Profiles") setPage("Profiles");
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
  const hasChanges = JSON.stringify(draft) !== JSON.stringify(view.settings);
  const recording = view.phase === "recording";
  const processing = view.phase === "processing";
  const statusLabel = recording
    ? "Recording"
    : processing
      ? "Working"
      : needsSetup
        ? "Setup needed"
        : "Ready";
  const openSettings = (tab: SettingsTab) => {
    setSettingsTab(tab);
    setPage("Settings");
  };
  const openRecording = () => openSettings("Recording");
  const navItem = (name: Page, Icon: typeof Waves) => (
    <button
      key={name}
      aria-current={
        page === name || (page === "Profiles" && name === "Dictation")
          ? "page"
          : undefined
      }
      onClick={() => {
        setPage(name);
        setReturned(false);
      }}
    >
      <Icon />
      {name}
    </button>
  );
  return (
    <div className="app">
      <header className="sidebar">
        <div className="brand">
          <img src="/icon.svg" alt="" />
          <span>Conch</span>
        </div>
        <nav aria-label="Pages">
          {PAGES.map(([name, Icon]) => navItem(name, Icon))}
          {navItem("Settings", Sliders)}
        </nav>
        <div className="state" role="status" aria-label="Conch status">
          <span
            className={`light ${view.phase}${needsSetup ? " setup" : ""}`}
          />
          {statusLabel}
        </div>
      </header>
      <main className="page" ref={main}>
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
            <button className="link" onClick={() => openSettings("Logs")}>
              View logs
            </button>
          </Banner>
        )}
        {notice && (
          <Banner kind="notice" onDismiss={() => setNotice("")}>
            {notice}
          </Banner>
        )}
        {page === "Dictation" && (
          <Dictation
            view={view}
            setup={
              needsSetup && (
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
                  accessibility={
                    view.accessibility || view.platform === "linux"
                  }
                  microphone={view.microphone}
                  onPermission={() => void command("request_accessibility")}
                  onRepair={() => command("repair_accessibility")}
                  onRestart={() => void command("restart_for_accessibility")}
                  installationPath={view.installation_path}
                  busy={view.phase !== "idle" || view.downloading}
                  onMicrophone={() => void command("request_microphone")}
                  toggle={view.settings.activation === "toggle"}
                  clipboardOnly={view.platform === "linux"}
                  autoPaste={view.settings.auto_paste}
                  hotkey={view.settings.hotkey}
                  onSettings={openRecording}
                />
              )
            }
            canRecord={canRecord}
            text={text}
            dirty={dirty}
            onText={(next) => {
              setText(next);
              setDirty(true);
            }}
            saveEdit={saveEdit}
            command={command}
            onProfile={(id) => void chooseProfile(id)}
            onContext={(repositories) =>
              void save(withActive(view.settings, { repositories }), true)
            }
            onEditProfiles={() => setPage("Profiles")}
            returned={returned}
            onSettings={openRecording}
            onLogs={() => openSettings("Logs")}
          />
        )}
        {page === "Profiles" && (
          <>
            <PageHead title="Profiles">
              <button
                className="ghost"
                autoFocus
                onClick={() => {
                  setPage("Dictation");
                  setReturned(true);
                }}
              >
                <Back />
                Back to Dictation
              </button>
            </PageHead>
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
              assistants={view.assistants}
              claudeModels={view.claude_models}
            />
          </>
        )}
        {page === "Vocabulary" && (
          <Vocabulary
            tab={vocabularyTab}
            onTab={setVocabularyTab}
            view={view}
            draft={draft}
            onChange={setDraft}
            refreshing={busy}
            onChoose={() => void chooseRepository()}
            onRefresh={async () => {
              setBusy(true);
              await command("refresh");
              setBusy(false);
            }}
          />
        )}
        {page === "History" && (
          <>
            <PageHead title="History" />
            <History
              enabled={view.settings.keep_history}
              keep={draft.keep_history}
              onKeep={(keep_history) => setDraft({ ...draft, keep_history })}
              revision={view.history_revision}
            />
          </>
        )}
        {page === "Settings" && (
          <SettingsPage
            tab={settingsTab}
            onTab={setSettingsTab}
            view={view}
            draft={draft}
            onChange={(patch) => setDraft((d) => d && { ...d, ...patch })}
            command={command}
            onCapture={captureShortcut}
          />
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

import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  useState,
} from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ComputerUsePage } from "./ComputerUse";
import { Dictation } from "./Dictation";
import { DictationOptions } from "./DictationOptions";
import { History } from "./History";
import { Profiles } from "./Profiles";
import { SettingsPage, type SettingsTab } from "./SettingsPage";
import { Setup } from "./Setup";
import { Vocabulary, type VocabularyTab } from "./Vocabulary";
import { Book, Clock, Pointer, Sliders, Waves } from "./icons";
import { Banner, PageHead, SubPages } from "./ui";
import { activeProfile, withProfile, withRepositories } from "./types";
import { unchanged } from "./draft";
import { useSettings } from "./useSettings";
import { modelForLanguage, voiceDetection } from "./models";
import type { Profile, Settings } from "./types";

type Page =
  "Dictation" | "Vocabulary" | "History" | "Computer use" | "Settings";
const DICTATION_TABS = ["Dictate", "Profiles", "Options"] as const;
type DictationTab = (typeof DICTATION_TABS)[number];
/** The pages in the sidebar. */
const PAGES = [
  ["Dictation", Waves],
  ["Vocabulary", Book],
  ["History", Clock],
] as const;

/** Records a failed command in the log, so the error banner's link to Logs has an entry to show. */
function noted(error: unknown) {
  const message = String(error);
  invoke("logs_note", { message }).catch(() => undefined);
  return message;
}
export default function App() {
  const [page, setPage] = useState<Page>("Dictation");
  const [dictationTab, setDictationTab] = useState<DictationTab>("Dictate");
  const [vocabularyTab, setVocabularyTab] = useState<VocabularyTab>("Mappings");
  const [settingsTab, setSettingsTab] = useState<SettingsTab>("General");
  const [error, setError] = useState("");
  // A refresh that keeps failing is logged once.
  const settings = useSettings((error, repeated) =>
    setError(repeated ? String(error) : noted(error)),
  );
  const { view, draft, setDraft, saving, reload } = settings;
  const [notice, setNotice] = useState("");
  const fail = (error: unknown) => {
    setNotice("");
    setError(noted(error));
  };
  const [text, setText] = useState("");
  const [dirty, setDirty] = useState(false);
  const [percent, setPercent] = useState<number | null>(null);
  const [busy, setBusy] = useState(false);
  const [downloadingId, setDownloadingId] = useState<string | null>(null);
  const main = useRef<HTMLElement>(null);
  // A small window scrolls the whole page, so the next page must not open part way down.
  useLayoutEffect(() => {
    if (main.current) main.current.scrollTop = 0;
  }, [page, dictationTab, vocabularyTab, settingsTab]);
  const captureShortcut = useCallback(async (active: boolean) => {
    try {
      await invoke("shortcut_capture", { active });
    } catch (error) {
      setError(noted(error));
      throw error;
    }
  }, []);
  useEffect(() => {
    if (!dirty) setText(view?.result?.text ?? "");
  }, [view?.result?.text, dirty]);
  useEffect(() => {
    const unlisten = listen<[number, number]>("model-progress", (e) =>
      setPercent(Math.round((e.payload[0] / e.payload[1]) * 100)),
    );
    // Edit Profiles... in the menu bar menu opens the profiles.
    const opened = listen<string>("open-tab", (e) => {
      if (e.payload !== "Profiles") return;
      setPage("Dictation");
      setDictationTab("Profiles");
    });
    return () => {
      void unlisten.then((f) => f());
      void opened.then((f) => f());
    };
  }, []);
  async function command(name: string, args?: Record<string, unknown>) {
    setError("");
    setNotice("");
    try {
      await invoke(name, args);
      await reload();
      if (name === "repair_accessibility")
        setNotice(
          "Conch's old Accessibility entry was removed. Enable the installed copy in System Settings, then return here.",
        );
      return true;
    } catch (e) {
      fail(e);
      return false;
    }
  }
  /** Waits for a change of the saved settings and reports whether it succeeded. */
  async function saved(change: Promise<unknown>) {
    setError("");
    setNotice("");
    try {
      await change;
      return true;
    } catch (e) {
      fail(e);
      return false;
    }
  }
  async function save() {
    if (await saved(settings.save())) setNotice("Settings saved");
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
  /** Saves one change of the saved active profile. */
  function changeActive(
    patch: (profile: Profile, settings: Settings) => Partial<Profile>,
  ) {
    const { id } = activeProfile(view!.settings);
    return saved(
      settings.change((s) => {
        const profile = s.profiles.find((p) => p.id === id);
        if (!profile) throw "That profile no longer exists";
        return withProfile(s, id, patch(profile, s));
      }),
    );
  }
  // The draft can hold an unsaved language that the saved model lacks, so each keeps a model
  // offered for its own language.
  const chooseRecognizer = (recognizer: string) =>
    changeActive((profile) => ({
      recognizer: modelForLanguage(view!.models, profile.language, recognizer),
    }));
  /** Saves the language and the model offered for it. */
  const chooseLanguage = (language: string) =>
    changeActive((profile) => ({
      language,
      recognizer: modelForLanguage(view!.models, language, profile.recognizer),
    }));
  /** Adds a repository to the context of the saved active profile, or removes it. */
  const chooseContext = async (repository: string, on: boolean) => {
    const others = (ids: string[]) => ids.filter((id) => id !== repository);
    const done = await changeActive(({ repositories }, current) => {
      if (!current.repositories.some(({ id }) => id === repository))
        throw "That repository no longer exists";
      return {
        repositories: [...others(repositories), ...(on ? [repository] : [])],
      };
    });
    if (done) setNotice("Settings saved");
  };
  async function chooseRepository() {
    try {
      const path = await invoke<string | null>("choose_repository");
      if (path)
        setDraft((current) =>
          withRepositories(current, [
            ...current.repositories,
            { id: crypto.randomUUID(), root: path, exclusions: [] },
          ]),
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
  const hasChanges = !unchanged(draft, view.settings);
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
  const navItem = (name: Page, Icon: typeof Waves) => (
    <button
      key={name}
      aria-current={page === name ? "page" : undefined}
      onClick={() => {
        setPage(name);
        // The recorder is what Dictation is for, so it comes first.
        setDictationTab("Dictate");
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
          {view.platform === "macos" && (
            <>
              <hr />
              {navItem("Computer use", Pointer)}
            </>
          )}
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
              // A notice that the error covered is old news by now.
              setNotice("");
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
        {notice && !error && (
          <Banner kind="notice" onDismiss={() => setNotice("")}>
            {notice}
          </Banner>
        )}
        {page === "Dictation" && (
          <>
            <PageHead title="Dictation" />
            <SubPages
              label="Dictation pages"
              names={DICTATION_TABS}
              value={dictationTab}
              onChange={setDictationTab}
            />
          </>
        )}
        {page === "Dictation" && dictationTab === "Dictate" && (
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
                  onSettings={() => setDictationTab("Options")}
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
            onProfile={(id) => void command("choose_profile", { id })}
            onContext={(id, on) => void chooseContext(id, on)}
            onLogs={() => openSettings("Logs")}
          />
        )}
        {page === "Dictation" && dictationTab === "Profiles" && (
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
        )}
        {page === "Dictation" && dictationTab === "Options" && (
          <DictationOptions
            view={view}
            draft={draft}
            onChange={(patch) => setDraft((d) => ({ ...d, ...patch }))}
            command={command}
            onCapture={captureShortcut}
          />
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
        {page === "Computer use" && (
          <ComputerUsePage
            view={view}
            draft={draft.computer_use}
            onChange={(patch) =>
              setDraft((d) => ({
                ...d,
                computer_use: { ...d.computer_use, ...patch },
              }))
            }
            command={command}
            onCapture={captureShortcut}
          />
        )}
        {page === "Settings" && (
          <SettingsPage
            tab={settingsTab}
            onTab={setSettingsTab}
            view={view}
            draft={draft}
            onChange={(patch) => setDraft((d) => ({ ...d, ...patch }))}
            command={command}
          />
        )}
        {hasChanges && (
          <footer className="savebar">
            <span>Unsaved changes</span>
            <button
              className="ghost"
              disabled={saving}
              onClick={() => setDraft(structuredClone(view.settings))}
            >
              Discard changes
            </button>
            <button
              className="primary"
              disabled={saving || view.phase !== "idle"}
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

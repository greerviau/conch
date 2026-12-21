export type Repository = {
  id: string;
  root: string;
  exclusions: string[];
};
export type Mapping = {
  phrase: string;
  replacement: string;
  repository: string | null;
  enabled: boolean;
};
export type Cleanup = {
  /** Hesitation tokens by language code. */
  fillers: Record<string, string[]>;
  excluded: string[];
  /** The endpoint local Enhanced cleanup uses, shared by every profile. */
  endpoint: string;
  model: string;
  /** The model Claude Code cleanup uses, shared by every profile. */
  claude_model: string;
};
/** A command-line assistant cleanup can use. Its id is the Enhanced cleanup choice. */
export type Assistant = { id: string; name: string; installed: boolean };
export type AssistantModel = { id: string; label: string };
/** The recognition language and model, Enhanced cleanup, and repository context of a recording. */
export type Profile = {
  id: string;
  name: string;
  /** ISO code from the language table, or `auto`. */
  language: string;
  recognizer: string;
  /** Enhanced cleanup: disabled, managed, claude, codex, or local. */
  enhanced: string;
  /** Ids of the repositories that supply context. */
  repositories: string[];
  auto_accept: boolean;
};
export type Settings = {
  repositories: Repository[];
  mappings: Mapping[];
  cleanup: Cleanup;
  hotkey: string;
  activation: string;
  auto_paste: boolean;
  keep_history: boolean;
  /** Input device name. Empty follows the system input. */
  microphone: string;
  show_overlay: boolean;
  check_updates: boolean;
  /** Never empty. */
  profiles: Profile[];
  active_profile: string;
  computer_use: ComputerUse;
};
/** The profile a recording uses: the active one, or the first when the id is unknown. */
export const activeProfile = (settings: Settings) =>
  settings.profiles.find((p) => p.id === settings.active_profile) ??
  settings.profiles[0];
/** `settings` with the profile `id` changed by `patch`. */
export const withProfile = (
  settings: Settings,
  id: string,
  patch: Partial<Profile>,
): Settings => ({
  ...settings,
  profiles: settings.profiles.map((p) =>
    p.id === id ? { ...p, ...patch } : p,
  ),
});
/**
 * `settings` with `repositories` as the repository list. A repository that is
 * new supplies context to the active profile, and a removed one leaves every profile.
 */
export const withRepositories = (
  settings: Settings,
  repositories: Repository[],
): Settings => {
  const added = repositories
    .filter((r) => !settings.repositories.some((old) => old.id === r.id))
    .map((r) => r.id);
  const kept = new Set(repositories.map((r) => r.id));
  const active = activeProfile(settings).id;
  return {
    ...settings,
    repositories,
    profiles: settings.profiles.map((p) => ({
      ...p,
      repositories: [
        ...p.repositories.filter((id) => kept.has(id)),
        ...(p.id === active ? added : []),
      ],
    })),
  };
};
/** Whether a mapping belongs to a repository that was removed. It applies nowhere. */
export const orphaned = (mapping: Mapping, repositories: Repository[]) =>
  mapping.repository !== null &&
  !repositories.some((r) => r.id === mapping.repository);
export type Candidate = { text: string; repository: string; file: string };
export type ResultText = {
  raw: string;
  text: string;
  basic: string;
  status: string;
  edits: { original: string; replacement: string }[];
  suggestions: {
    original: string;
    candidates: Candidate[];
    conflict: boolean;
  }[];
};
export type IndexStatus = {
  available: boolean;
  incomplete: boolean;
  skipped: number;
  entries: number;
};
/** Repository id, index state, and the Unix time of the last refresh. */
export type IndexRow = [string, IndexStatus, number];
export type Term = { text: string; repository: string; file: string };
export type TermPage = { items: Term[]; total: number };
export type HistoryEntry = {
  id: number;
  /** Unix time the result was delivered. */
  created: number;
  text: string;
  raw: string;
};
export type HistoryPage = { items: HistoryEntry[]; total: number };
export type LogEntry = {
  /** Unix time in milliseconds. */
  time: number;
  level: "info" | "warn" | "error";
  source: string;
  message: string;
  detail?: string;
};
export type LogPage = {
  items: LogEntry[];
  /** Entries that match the filters. */
  total: number;
  /** Entries in the log before filtering. */
  all: number;
  /** Every source that has an entry, sorted. */
  sources: string[];
  /** Size of the log files on disk. */
  bytes: number;
};
/** A model the catalog offers, with whether it is on disk. Engine is null for voice detection. */
export type ModelView = {
  id: string;
  label: string;
  note: string;
  /** Bytes. */
  size: number;
  engine: "whisper" | "transcribe" | "llama" | null;
  /** ISO codes of the languages the model recognizes. */
  languages: string[];
  /** The English-only model offered in place of this one for English. */
  english_variant: string | null;
  ready: boolean;
};
export type Language = { code: string; name: string };
export type View = {
  settings: Settings;
  phase: string;
  result: ResultText | null;
  error: string;
  indexes: IndexRow[];
  /** The id of the newest history entry, or 0. */
  history_revision: number;
  /** Changes whenever the log changes. */
  logs_revision: number;
  models: ModelView[];
  assistants: Assistant[];
  /** The models Claude Code cleanup offers, the default first. */
  claude_models: AssistantModel[];
  /** Every recognition language, in the order of the Whisper table. */
  languages: Language[];
  accessibility: boolean;
  installation_path?: string | null;
  platform: string;
  downloading: boolean;
  microphone: string;
  can_retry: boolean;
  shortcuts_available: boolean;
  version: string;
  update: UpdateStatus;
};
export type UpdateStatus = { state: string; detail?: string };
export const folderName = (root: string) =>
  root.split(/[\\/]/).filter(Boolean).pop() ?? root;

/** What computer use may do in an app, from the widest to the strictest. */
/** What Conch asks about in an app. "free" is nothing, and only for one app at a time. */
export type Access = "free" | "sensitive" | "every" | "blocked";
export type AppRule = { name: string; access: Access };
/** A wake word that comes from an openWakeWord file. */
export type WakeModel = { file: string; name: string };
export type Position =
  | "top-left"
  | "top"
  | "top-right"
  | "left"
  | "center"
  | "right"
  | "bottom-left"
  | "bottom"
  | "bottom-right";
export type ComputerUse = {
  enabled: boolean;
  shortcut: string;
  assistant: "claude" | "codex" | "hermes";
  /** The Claude model, and the Codex one. */
  model: string;
  codex_model: string;
  /** The address of the Hermes server. */
  hermes: string;
  /** What the assistant always knows, in the user's words. */
  context: string;
  /** Whether Conch remembers what the user asks it to, and what that was. */
  remember: boolean;
  memories: string[];
  /** Whether the microphone stays on after a request until the widget closes. */
  keep_open: boolean;
  /** Whether a wake word starts a request. */
  wake: boolean;
  /** Which of the two lists below Conch listens for. */
  wake_by: "phrase" | "file";
  wake_words: string[];
  /** Wake words that come from openWakeWord files. */
  wake_models: WakeModel[];
  sensitivity: "low" | "balanced" | "high";
  /** Whether Jev judges what is meant for Conch and when a request is finished. */
  judge: boolean;
  /** What happens before the user has finished speaking. */
  early: "nothing" | "prepare" | "act";
  /** Where answers show. */
  answers: "screen" | "widget";
  /** How large the answers on the screen are. */
  answer_size: "small" | "medium" | "large";
  /** Whether an answer can draw on the screen. */
  draw: boolean;
  speak: boolean;
  /** The voice of spoken answers, or "system". */
  voice: string;
  quality: "fast" | "balanced" | "best";
  /** Where the widget opens on the screen. */
  position: Position;
  /** The widget as one line, or with its steps and the words it hears. */
  size: "small" | "full";
  /** Whether the widget leaves the screen while an app fills it. */
  tuck: boolean;
  /** How many seconds an answer stays, or 0 when it stays. */
  linger: number;
  /** What counts as a yes when Conch asks: only a click, also a whole phrase, or also a yes. */
  approval: "click" | "phrase" | "yes";
  /** Whether actions in a row skip the wait for what each one opens. */
  quick: boolean;
  /** The access of every app without a rule. */
  access: Access;
  /** The access of terminals, code editors, and System Settings without a rule. */
  careful: Access;
  apps: AppRule[];
};
/** What computer use needs on this Mac. */
export type Needs = {
  driver: boolean;
  accessibility: boolean;
  screen: boolean;
  assistant: boolean;
  /** Whether Conch may hear what the Mac plays, to hear the user over it. */
  sound: "allowed" | "denied" | "unasked" | "unknown";
  /** Why the assistant cannot work. */
  problem: string;
};
/** What the settings of computer use offer. */
export type Choices = {
  codex_models: { id: string; label: string }[];
  voices: { id: string; label: string }[];
  /** Whether the neural voice is downloaded, and its size in bytes. */
  speech: boolean;
  speech_size: number;
  /** The installed apps, by name. */
  apps: string[];
};
/** What the widget shows of the listening. */
export type Sight = {
  state: "off" | "waiting" | "live" | "listening" | "finishing" | "muted";
  /** Whether the microphone stays on, also while it is muted. */
  open: boolean;
  /** Whether it is on for what the user says, and not only for a wake word or the end of a mute. */
  on: boolean;
  /** The request so far. */
  words: string;
  /** Why what was said had no effect. */
  notice: string;
  /** The wake word that works now, or nothing. */
  wake: string;
  /** What to say to allow the action that Conch asks about, when that works. */
  yes: string;
  /** Whether the microphone also hears other apps, because macOS does not let Conch know what
   * they play. */
  echoes: boolean;
};
/** How the widget looks: one line, or the whole request. */
export type Look = {
  small: boolean;
  /** The shortcut that opens the widget. */
  shortcut: string;
};
/** What the widget shows. */
export type Board = {
  state: "idle" | "working" | "done" | "stopped" | "failed";
  phase:
    | null
    | "looking"
    | "thinking"
    | "typing"
    | "speaking"
    | "dictating"
    | "mouse";
  app: string;
  steps: { text: string; state: "running" | "done" | "failed" | "stopped" }[];
  question: null | {
    number: number;
    step: string;
    reason: string;
    app: string;
    window: string;
    fields: string[];
    /** Whether Conch could read only a part of the window. */
    partial: boolean;
  };
  reply: string;
  /** What Conch remembers since this request, which the user can undo. */
  saved: string;
  /** Whether the reply is on the screen, so the widget does not repeat it. */
  onscreen: boolean;
};

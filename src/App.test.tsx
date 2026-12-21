import { afterEach, beforeEach, it, expect, vi } from "vitest";
import {
  render,
  screen,
  fireEvent,
  cleanup,
  waitFor,
  act,
  within,
} from "@testing-library/react";
import { Profiler } from "react";
import App from "./App";
import { same } from "./draft";
import { IndicatorView } from "./RecordingIndicator";
import { LANGUAGES, catalog } from "./testModels";
const ipc = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc }));
const events = vi.hoisted(() => ({
  progress: null as null | ((event: { payload: [number, number] }) => void),
  openTab: null as null | ((event: { payload: string }) => void),
}));
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(
    async (name: string, callback: (event: { payload: unknown }) => void) => {
      if (name === "model-progress") events.progress = callback;
      if (name === "open-tab") events.openTab = callback;
      return () => {};
    },
  ),
}));
const fixture = () => ({
  settings: {
    repositories: [] as { id: string; root: string; exclusions: string[] }[],
    mappings: [],
    hotkey: "Control+Space",
    activation: "push",
    auto_paste: true,
    keep_history: false,
    microphone: "",
    show_overlay: true,
    check_updates: true,
    cleanup: {
      fillers: { en: ["um", "uh"] } as Record<string, string[]>,
      excluded: [],
      endpoint: "",
      model: "",
      claude_model: "claude-haiku-5-5",
    },
    profiles: [
      {
        id: "default",
        name: "Default",
        language: "en",
        recognizer: "tiny.en",
        enhanced: "disabled",
        repositories: [] as string[],
        auto_accept: false,
      },
    ],
    active_profile: "default",
    computer_use: {
      enabled: false,
      shortcut: "CommandOrControl+Shift+KeyK",
      assistant: "claude",
      model: "claude-opus-5-5",
      codex_model: "gpt-6.2-sol",
      hermes: "http://127.0.0.1:8642",
      context: "",
      remember: false,
      memories: [],
      keep_open: false,
      wake: false,
      wake_by: "phrase",
      wake_words: ["Hey Jarvis"],
      wake_models: [] as { file: string; name: string }[],
      sensitivity: "balanced",
      judge: false,
      early: "prepare",
      answers: "screen",
      answer_size: "small",
      draw: true,
      speak: false,
      voice: "F1",
      quality: "balanced",
      position: "bottom-right",
      linger: 30,
      approval: "click",
      quick: true,
      access: "sensitive",
      careful: "every",
      apps: [],
    },
  },
  phase: "idle",
  result: null as null | ReturnType<typeof suggestionResult>,
  error: "",
  indexes: [],
  history_revision: 0,
  logs_revision: 0,
  models: catalog(),
  assistants: [
    { id: "claude", name: "Claude Code", installed: true },
    { id: "codex", name: "Codex", installed: false },
  ],
  claude_models: [
    { id: "claude-haiku-5-5", label: "Claude Haiku 5.5" },
    { id: "claude-sonnet-5-5", label: "Claude Sonnet 5.5" },
    { id: "claude-opus-5-5", label: "Claude Opus 5.5" },
  ],
  languages: LANGUAGES,
  accessibility: false,
  microphone: "unknown",
  platform: "macos",
  downloading: false,
  can_retry: false,
  shortcuts_available: true,
  version: "0.2.2",
  update: { state: "idle" } as { state: string; detail?: string },
});
let view = fixture();
let holdDownload: Promise<void> | null = null;
const install = (...ids: string[]) =>
  view.models.forEach((model) => {
    if (ids.includes(model.id)) model.ready = true;
  });
beforeEach(() => {
  view = fixture();
  holdDownload = null;
  events.progress = null;
  ipc.mockReset();
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "view") return structuredClone(view);
      if (name === "download") {
        // Downloading a recognizer also installs the voice detection model.
        const id = args?.id as string;
        await holdDownload;
        install(id, ...(id === "s1-mini" ? [] : ["silero-vad"]));
        return;
      }
      if (name === "logs_page")
        return { items: [], total: 0, all: 0, sources: [], bytes: 0 };
      if (name === "history_page") return { items: [], total: 0 };
      if (name === "microphones")
        return ["Built-in Microphone", "USB Microphone"];
      if (name === "set_hotkey")
        view.settings = {
          ...view.settings,
          hotkey: args?.hotkey as string,
        };
      if (name === "save_settings") {
        if (!same(args?.before, view.settings))
          throw "The settings changed during the save. Save again.";
        view.settings = args?.settings as typeof view.settings;
      }
      return;
    },
  );
});
afterEach(cleanup);
it("starts model setup directly from the dictation page and enables recording on completion", async () => {
  view.microphone = "granted";
  render(<App />);
  const download = await screen.findByRole("button", {
    name: "Download Tiny (English), 77.7 MB",
  });
  expect(
    (
      screen.getByRole("button", {
        name: "Start recording",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
  fireEvent.click(download);
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("download", { id: "tiny.en" }),
  );
  await waitFor(() =>
    expect(
      (
        screen.getByRole("button", {
          name: "Start recording",
        }) as HTMLButtonElement
      ).disabled,
    ).toBe(false),
  );
  expect(
    ipc.mock.calls.some(
      ([name, args]) => name === "download" && args?.id === "s1-mini",
    ),
  ).toBe(false);
});
it("keeps recording off until the voice detection model is installed with the recognizer", async () => {
  view.microphone = "granted";
  install("tiny.en");
  render(<App />);
  expect(
    await screen.findByRole("button", {
      name: "Download Voice detection (Silero), 0.9 MB",
    }),
  ).toBeTruthy();
  expect(
    (
      screen.getByRole("button", {
        name: "Start recording",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(true);
});
it("tells a copy that has the recognizer but not voice detection that one small file is missing", async () => {
  install("tiny.en");
  render(<App />);
  expect(await screen.findByText(/0\.9 MB voice detection model/)).toBeTruthy();
  fireEvent.click(
    screen.getByRole("button", {
      name: "Download Voice detection (Silero), 0.9 MB",
    }),
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("download", { id: "tiny.en" }),
  );
});
it("names the saved recognition model on the setup download", async () => {
  view.settings.profiles[0].recognizer = "small.en";
  render(<App />);
  fireEvent.click(
    await screen.findByRole("button", {
      name: "Download Small (English), 487.6 MB",
    }),
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("download", { id: "small.en" }),
  );
});
it("saves a recognition model picked on the setup card at once, without the Settings save bar", async () => {
  render(<App />);
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Recognition model" }),
    { target: { value: "small.en" } },
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: profileWith({ recognizer: "small.en" }),
    }),
  );
  expect(
    await screen.findByRole("button", {
      name: "Download Small (English), 487.6 MB",
    }),
  ).toBeTruthy();
  expect(screen.queryByText("Unsaved changes")).toBeNull();
});
it("keeps unsaved edits when the setup card saves a recognition model", async () => {
  render(<App />);
  await openWords();
  fireEvent.change(await screen.findByLabelText("Hesitation tokens"), {
    target: { value: "um, uh, er" },
  });
  fireEvent.click(await screen.findByRole("button", { name: "Dictation" }));
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Recognition model" }),
    { target: { value: "base.en" } },
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: expect.objectContaining({
        profiles: [expect.objectContaining({ recognizer: "base.en" })],
        cleanup: expect.objectContaining({ fillers: { en: ["um", "uh"] } }),
      }),
    }),
  );
  await openWords();
  expect(
    ((await screen.findByLabelText("Hesitation tokens")) as HTMLInputElement)
      .value,
  ).toBe("um, uh, er");
  await openProfiles();
  expect(
    (
      screen.getByRole("combobox", {
        name: "Recognition model",
      }) as HTMLSelectElement
    ).value,
  ).toBe("base.en");
});
it("lets the user choose a larger recognition model, download it, and save the choice", async () => {
  install("tiny.en", "silero-vad");
  render(<App />);
  await openProfiles();
  const choice = (await screen.findByRole("combobox", {
    name: "Recognition model",
  })) as HTMLSelectElement;
  expect(choice.value).toBe("tiny.en");
  expect(Array.from(choice.options).map((option) => option.value)).toEqual([
    "tiny.en",
    "base.en",
    "small.en",
    "large-v3-turbo",
  ]);
  fireEvent.change(choice, { target: { value: "small.en" } });
  fireEvent.click(
    await screen.findByRole("button", {
      name: "Download Small (English), 487.6 MB",
    }),
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("download", { id: "small.en" }),
  );
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: profileWith({ recognizer: "small.en" }),
    }),
  );
});
it("offers no download for a recognition model that is already installed", async () => {
  install("tiny.en", "base.en", "silero-vad");
  render(<App />);
  await openProfiles();
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Recognition model" }),
    { target: { value: "base.en" } },
  );
  expect(screen.queryByRole("button", { name: /^Download Base/ })).toBeNull();
});
/** Clicks the buttons with these names in turn. */
const go = async (...names: string[]) => {
  for (const name of names)
    fireEvent.click(await screen.findByRole("button", { name }));
};
const openOptions = () => go("Dictation", "Options");
const openSettings = () => go("Settings", "General");
const openMappings = () => go("Vocabulary", "Mappings");
const openRepositories = () => go("Vocabulary", "Repositories");
const openWords = () => go("Vocabulary", "Cleanup words");
const openProfiles = () => go("Dictation", "Profiles");
/** Saved settings whose only profile matches `patch`. */
const profileWith = (patch: Record<string, unknown>) =>
  expect.objectContaining({ profiles: [expect.objectContaining(patch)] });
const savedSettings = async () => {
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", expect.anything()),
  );
  const call = ipc.mock.calls.find(([name]) => name === "save_settings");
  return call?.[1].settings as typeof view.settings;
};
it("has no cleanup mode: Basic cleanup always runs and blank hesitation tokens remove nothing", async () => {
  render(<App />);
  await openWords();
  expect(screen.queryByRole("combobox", { name: "Mode" })).toBeNull();
  expect(screen.getByLabelText("Hesitation tokens")).toBeTruthy();
  expect(screen.getByText(/leave blank to remove nothing/i)).toBeTruthy();
});
it("turns Enhanced cleanup off by default and offers the S1-mini download only for the managed choice", async () => {
  render(<App />);
  await openProfiles();
  const choice = (await screen.findByRole("combobox", {
    name: "Enhanced cleanup",
  })) as HTMLSelectElement;
  expect(choice.value).toBe("disabled");
  expect(Array.from(choice.options).map((option) => option.value)).toEqual([
    "disabled",
    "managed",
    "claude",
    "codex",
    "local",
  ]);
  expect(
    screen.queryByRole("button", { name: /download s1-mini/i }),
  ).toBeNull();
  expect(screen.queryByLabelText("Endpoint")).toBeNull();
  fireEvent.change(choice, { target: { value: "managed" } });
  fireEvent.click(
    await screen.findByRole("button", {
      name: "Download S1-mini by Superwhisper, 484.2 MB",
    }),
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("download", { id: "s1-mini" }),
  );
  expect((await savedSettings()).profiles[0].enhanced).toBe("managed");
});
it("asks for an endpoint when Enhanced cleanup uses a local model", async () => {
  render(<App />);
  await openProfiles();
  const choice = await screen.findByRole("combobox", {
    name: "Enhanced cleanup",
  });
  fireEvent.change(choice, { target: { value: "local" } });
  expect(await screen.findByLabelText("Endpoint")).toBeTruthy();
  expect(screen.queryByText(/dictated text leaves this device/i)).toBeNull();
  fireEvent.change(choice, { target: { value: "disabled" } });
  expect(screen.queryByLabelText("Endpoint")).toBeNull();
});
it("cleans with the installed Claude Code after naming the destination, with a model and no key", async () => {
  render(<App />);
  await openProfiles();
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Enhanced cleanup" }),
    { target: { value: "claude" } },
  );
  const model = (await screen.findByRole("combobox", {
    name: "Claude model",
  })) as HTMLSelectElement;
  expect(model.value).toBe("claude-haiku-5-5");
  expect(Array.from(model.options).map((option) => option.text)).toEqual([
    "Claude Haiku 5.5",
    "Claude Sonnet 5.5",
    "Claude Opus 5.5",
  ]);
  expect(screen.getByText(/dictated text leaves this device/i)).toBeTruthy();
  expect(screen.getByText(/Anthropic/)).toBeTruthy();
  expect(screen.getByText("Claude Code is installed.")).toBeTruthy();
  expect(screen.queryByLabelText("Endpoint")).toBeNull();
  expect(screen.queryByLabelText("API key")).toBeNull();
  fireEvent.change(model, { target: { value: "claude-sonnet-5-5" } });
  const saved = await savedSettings();
  expect(saved.profiles[0].enhanced).toBe("claude");
  expect(saved.cleanup.claude_model).toBe("claude-sonnet-5-5");
});
it("says when the chosen assistant is not installed", async () => {
  render(<App />);
  await openProfiles();
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Enhanced cleanup" }),
    { target: { value: "codex" } },
  );
  expect(await screen.findByText(/Codex is not installed/)).toBeTruthy();
  expect(screen.getByText(/OpenAI/)).toBeTruthy();
  expect(screen.queryByRole("combobox", { name: "Claude model" })).toBeNull();
});
it("follows the system microphone until the user picks a device, then saves its name", async () => {
  render(<App />);
  await openSettings();
  const choice = (await screen.findByRole("combobox", {
    name: "Microphone",
  })) as HTMLSelectElement;
  await waitFor(() => expect(choice.options.length).toBe(3));
  expect(choice.value).toBe("");
  expect(
    Array.from(choice.options).map((option) => option.textContent),
  ).toEqual(["System default", "Built-in Microphone", "USB Microphone"]);
  fireEvent.change(choice, { target: { value: "USB Microphone" } });
  expect((await savedSettings()).microphone).toBe("USB Microphone");
});
it("keeps a saved microphone in the list when it is unplugged", async () => {
  view.settings.microphone = "Studio Mic";
  render(<App />);
  await openSettings();
  const choice = (await screen.findByRole("combobox", {
    name: "Microphone",
  })) as HTMLSelectElement;
  expect(choice.value).toBe("Studio Mic");
  expect(screen.getByText(/not connected/i)).toBeTruthy();
});
it("pastes automatically by default and saves copy-only when the user turns it off", async () => {
  render(<App />);
  await openOptions();
  const toggle = (await screen.findByRole("checkbox", {
    name: "Automatic paste",
  })) as HTMLInputElement;
  expect(toggle.checked).toBe(true);
  fireEvent.click(toggle);
  expect(screen.getByText(/^Conch only copies/)).toBeTruthy();
  expect((await savedSettings()).auto_paste).toBe(false);
});
it("skips the paste permission step in setup when automatic paste is off", async () => {
  view.settings.auto_paste = false;
  view.microphone = "granted";
  install("tiny.en", "silero-vad");
  render(<App />);
  expect(
    await screen.findByRole("button", { name: "Start recording" }),
  ).toBeTruthy();
  expect(screen.queryByRole("region", { name: "Dictation setup" })).toBeNull();
  expect(
    screen.queryByRole("button", { name: "Enable automatic paste" }),
  ).toBeNull();
});
it("offers automatic-paste permission from setup", async () => {
  render(<App />);
  fireEvent.click(
    await screen.findByRole("button", { name: "Enable automatic paste" }),
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("request_accessibility", undefined),
  );
});
it("pauses the registered shortcut during capture and saves a detected chord", async () => {
  render(<App />);
  await openOptions();
  fireEvent.click(screen.getByRole("button", { name: "Change shortcut" }));
  const capture = await screen.findByRole("button", {
    name: "Press your shortcut",
  });
  expect(ipc).toHaveBeenCalledWith("shortcut_capture", { active: true });
  fireEvent.keyDown(capture, {
    key: "k",
    code: "KeyK",
    ctrlKey: true,
    altKey: true,
  });
  fireEvent.keyUp(capture, { key: "Alt", code: "AltLeft" });
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("shortcut_capture", { active: false }),
  );
  await waitFor(() => expect(view.settings.hotkey).toBe("Control+Alt+KeyK"));
  await settled();
  expect(screen.queryByRole("button", { name: "Save changes" })).toBeNull();
});
it("shows recording progress without interactive controls in the overlay", () => {
  render(
    <IndicatorView
      state={{
        visible: true,
        mode: "recording",
        label: "Listening",
        hint: "Release shortcut to finish",
        starting: false,
        level: 0.8,
        seconds: 65,
        profile: "",
        profiles: [],
      }}
    />,
  );
  expect(screen.getByRole("status").textContent).toContain("1:05");
  expect(screen.queryAllByRole("button")).toHaveLength(0);
});

it("shows clipboard fallback on Linux settings instead of an unsupported permission action", async () => {
  view.platform = "linux";
  view.microphone = "system";
  render(<App />);
  fireEvent.click(await screen.findByRole("button", { name: "Settings" }));
  expect(
    screen.queryByRole("button", { name: "Open paste permissions" }),
  ).toBeNull();
  expect(
    screen.queryByRole("button", { name: "Check microphone access" }),
  ).toBeNull();
  expect(screen.getByText(/paste manually/i)).toBeTruthy();
});

it("activates a captured shortcut immediately without saving unrelated settings", async () => {
  render(<App />);
  await openOptions();
  fireEvent.change(screen.getByLabelText("Activation"), {
    target: { value: "toggle" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Change shortcut" }));
  const capture = await screen.findByRole("button", {
    name: "Press your shortcut",
  });
  fireEvent.keyDown(capture, {
    key: "j",
    code: "KeyJ",
    ctrlKey: true,
    shiftKey: true,
  });
  fireEvent.keyUp(capture, { key: "Shift", code: "ShiftLeft" });
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("set_hotkey", {
      hotkey: "Control+Shift+KeyJ",
    }),
  );
  expect(await screen.findByText("Ctrl + Shift + J")).toBeTruthy();
  expect(ipc.mock.calls.some(([name]) => name === "save_settings")).toBe(false);
  expect((screen.getByLabelText("Activation") as HTMLSelectElement).value).toBe(
    "toggle",
  );
  expect(saveButton().disabled).toBe(false);
});
it("activates a single key as the shortcut", async () => {
  render(<App />);
  await openOptions();
  fireEvent.click(screen.getByRole("button", { name: "Change shortcut" }));
  const capture = await screen.findByRole("button", {
    name: "Press your shortcut",
  });
  fireEvent.keyDown(capture, { key: "F5", code: "F5" });
  fireEvent.keyUp(capture, { key: "F5", code: "F5" });
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("set_hotkey", { hotkey: "F5" }),
  );
});
it("saves the choice to stop checking for updates automatically", async () => {
  render(<App />);
  await openSettings();
  fireEvent.click(
    await screen.findByRole("checkbox", {
      name: "Check for updates automatically",
    }),
  );
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: expect.objectContaining({ check_updates: false }),
    }),
  );
});
it("saves the Auto-accept choice", async () => {
  render(<App />);
  await openProfiles();
  const toggle = await screen.findByRole("checkbox", {
    name: "Auto-accept repository suggestions",
  });
  expect((toggle as HTMLInputElement).checked).toBe(false);
  fireEvent.click(toggle);
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: profileWith({ auto_accept: true }),
    }),
  );
});
it("saves the Keep history choice from the History page", async () => {
  render(<App />);
  await go("History");
  const toggle = await screen.findByRole("checkbox", {
    name: "Keep history of results",
  });
  expect((toggle as HTMLInputElement).checked).toBe(false);
  fireEvent.click(toggle);
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: expect.objectContaining({ keep_history: true }),
    }),
  );
});
it("says History is off on the History page and keeps the switch off the Settings page", async () => {
  render(<App />);
  await go("History");
  expect(await screen.findByText("History is off")).toBeTruthy();
  await openSettings();
  expect(
    screen.queryByRole("checkbox", { name: "Keep history of results" }),
  ).toBeNull();
});
it("opens the logs inside Settings", async () => {
  render(<App />);
  await go("Settings");
  const tabs = screen.getByRole("navigation", { name: "Settings pages" });
  fireEvent.click(within(tabs).getByRole("button", { name: "Logs" }));
  expect(
    await screen.findByText(/never contain audio, transcripts, result text/),
  ).toBeTruthy();
  expect(ipc).toHaveBeenCalledWith("logs_page", expect.anything());
});
it("keeps timing off the Dictation page and links its status line to the logs", async () => {
  view.result = {
    ...suggestionResult(false),
    suggestions: [],
    status: "Copied; paste requested",
  };
  render(<App />);
  const note = await screen.findByText(/Copied; paste requested/);
  expect(note.textContent).not.toMatch(/Stop to text|\d+ ms/);
  fireEvent.click(
    screen.getByRole("button", { name: "Timing and details in Logs" }),
  );
  expect(
    await screen.findByText(/never contain audio, transcripts, result text/),
  ).toBeTruthy();
});
it("links an error the app reported to the logs", async () => {
  view.error = "Global hotkey unavailable; use the recording controls";
  render(<App />);
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("Global hotkey unavailable");
  fireEvent.click(within(alert).getByRole("button", { name: "View logs" }));
  expect(
    await screen.findByText(/never contain audio, transcripts, result text/),
  ).toBeTruthy();
});
it("dismisses an error the app reported until another one arrives", async () => {
  view.error = "No speech recognized";
  const base = ipc.getMockImplementation()!;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "dismiss_error" && args?.message === view.error)
        view.error = "";
      return base(name, args);
    },
  );
  render(<App />);
  const alert = await screen.findByRole("alert");
  fireEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));
  await waitFor(() => expect(screen.queryByRole("alert")).toBeNull());
  expect(ipc).toHaveBeenCalledWith("dismiss_error", {
    message: "No speech recognized",
  });
  // The next poll keeps it hidden.
  await new Promise((resolve) => setTimeout(resolve, 900));
  expect(screen.queryByRole("alert")).toBeNull();
  view.error = "No speech recognized";
  expect(await screen.findByRole("alert", {}, { timeout: 2000 })).toBeTruthy();
});
it("dismisses the Settings saved notice", async () => {
  install("tiny.en", "silero-vad");
  render(<App />);
  await openOptions();
  fireEvent.click(
    await screen.findByRole("checkbox", { name: "Floating indicator" }),
  );
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  const notice = await screen.findByText("Settings saved");
  fireEvent.click(
    within(notice.closest(".notice") as HTMLElement).getByRole("button", {
      name: "Dismiss",
    }),
  );
  expect(screen.queryByText("Settings saved")).toBeNull();
});
it("logs a failed command and links its error banner to the logs", async () => {
  view.microphone = "granted";
  install("tiny.en", "silero-vad");
  const base = ipc.getMockImplementation()!;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "start")
        throw "Enable Conch microphone access in Setup before recording";
      return base(name, args);
    },
  );
  render(<App />);
  fireEvent.click(
    await screen.findByRole("button", { name: "Start recording" }),
  );
  const alert = await screen.findByRole("alert");
  expect(alert.textContent).toContain("Enable Conch microphone access");
  expect(ipc).toHaveBeenCalledWith("logs_note", {
    message: "Enable Conch microphone access in Setup before recording",
  });
  fireEvent.click(within(alert).getByRole("button", { name: "View logs" }));
  expect(
    await screen.findByText(/never contain audio, transcripts, result text/),
  ).toBeTruthy();
});
it("logs a failed refresh once while it keeps failing, and again after it recovers", async () => {
  let broken = false;
  const base = ipc.getMockImplementation()!;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "view" && broken) throw "Cannot read indexes";
      return base(name, args);
    },
  );
  render(<App />);
  await screen.findByRole("button", { name: "Settings" });
  const notes = () =>
    ipc.mock.calls.filter(
      (c) => c[0] === "logs_note" && c[1].message === "Cannot read indexes",
    ).length;
  broken = true;
  await screen.findByRole("alert");
  await new Promise((resolve) => setTimeout(resolve, 1800));
  expect(notes()).toBe(1);
  broken = false;
  await new Promise((resolve) => setTimeout(resolve, 900));
  broken = true;
  await waitFor(() => expect(notes()).toBe(2), { timeout: 3000 });
});
it("shows the installed version and checks for updates on request", async () => {
  render(<App />);
  await openSettings();
  expect(await screen.findByText("Conch 0.2.2")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Check for updates" }));
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("check_update", undefined),
  );
});
it("offers an available update and installs it when idle", async () => {
  view.update = { state: "available", detail: "0.3.0" };
  render(<App />);
  await openSettings();
  expect(await screen.findByText("Version 0.3.0 is available.")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Install 0.3.0" }));
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("install_update", undefined),
  );
});
it("keeps the install button disabled while a recording is in progress", async () => {
  view.update = { state: "available", detail: "0.3.0" };
  view.phase = "recording";
  render(<App />);
  await openSettings();
  const install = await screen.findByRole("button", { name: "Install 0.3.0" });
  expect((install as HTMLButtonElement).disabled).toBe(true);
});
it("reports a failed update check", async () => {
  view.update = { state: "failed", detail: "Cannot reach the update server" };
  render(<App />);
  await openSettings();
  expect(
    await screen.findByText("Cannot reach the update server"),
  ).toBeTruthy();
});

it("shows only an animation and the timer while recording", () => {
  render(
    <IndicatorView
      state={{
        visible: true,
        mode: "recording",
        label: "Listening",
        hint: "Release",
        starting: false,
        level: 0.5,
        seconds: 7,
        profile: "",
        profiles: [],
      }}
    />,
  );
  const status = screen.getByRole("status");
  expect(status.getAttribute("data-mode")).toBe("recording");
  expect(status.querySelectorAll(".audio-bars span")).toHaveLength(5);
  expect(status.querySelector(".wave")).toBeNull();
  expect(status.textContent).toContain("0:07");
  expect(screen.queryByText("Release")).toBeNull();
});
it("shows the wave and the timer while processing", () => {
  render(
    <IndicatorView
      state={{
        visible: true,
        mode: "processing",
        label: "Preparing text",
        hint: "",
        starting: false,
        level: 0,
        seconds: 9,
        profile: "",
        profiles: [],
      }}
    />,
  );
  const status = screen.getByRole("status");
  expect(status.getAttribute("data-mode")).toBe("processing");
  expect(status.querySelectorAll(".wave span")).toHaveLength(5);
  expect(status.textContent).toContain("0:09");
});
it("shows the message of a delivery notice", () => {
  render(
    <IndicatorView
      state={{
        visible: true,
        mode: "notice",
        label: "Copied to clipboard",
        hint: "",
        starting: false,
        level: 0,
        seconds: 0,
        profile: "",
        profiles: [],
      }}
    />,
  );
  expect(screen.getByText("Copied to clipboard")).toBeTruthy();
  expect(screen.getByRole("status").querySelector(".audio-bars")).toBeNull();
});
it("offers every page in the sidebar and marks the open one", async () => {
  render(<App />);
  const pages = await screen.findByRole("navigation", { name: "Pages" });
  const names = () =>
    within(pages)
      .getAllByRole("button")
      .map((button) => button.textContent);
  expect(names()).toEqual([
    "Dictation",
    "Vocabulary",
    "History",
    "Computer use",
    "Settings",
  ]);
  const current = () =>
    within(pages)
      .getAllByRole("button")
      .filter((button) => button.getAttribute("aria-current") === "page")
      .map((button) => button.textContent);
  expect(current()).toEqual(["Dictation"]);
  for (const name of ["Vocabulary", "History", "Computer use", "Settings"]) {
    await go(name);
    expect(screen.getByRole("heading", { level: 1, name })).toBeTruthy();
    expect(current()).toEqual([name]);
  }
  await openProfiles();
  expect(
    screen.getByRole("heading", { level: 1, name: "Dictation" }),
  ).toBeTruthy();
  expect(current()).toEqual(["Dictation"]);
});
it("offers computer use on macOS only", async () => {
  view.platform = "linux";
  render(<App />);
  const pages = await screen.findByRole("navigation", { name: "Pages" });
  expect(
    within(pages).queryByRole("button", { name: "Computer use" }),
  ).toBeNull();
});
it("saves the computer use settings with the save bar", async () => {
  render(<App />);
  await go("Computer use");
  await go("Permissions");
  fireEvent.change(await screen.findByLabelText("Default app access"), {
    target: { value: "blocked" },
  });
  await go("Save changes");
  await waitFor(() =>
    expect(view.settings.computer_use.access).toBe("blocked"),
  );
});
it("keeps one save bar across the Vocabulary tabs", async () => {
  render(<App />);
  await openMappings();
  expect(screen.getByText("No mappings yet")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Save mappings" })).toBeNull();
  await go("Add mapping");
  fireEvent.change(screen.getByLabelText("Spoken phrase"), {
    target: { value: "git hub" },
  });
  expect(screen.getByText("Unsaved changes")).toBeTruthy();
  await go("Repositories");
  expect(screen.getByText("Unsaved changes")).toBeTruthy();
  expect(screen.getByText("No repositories yet")).toBeTruthy();
  await go("Mappings");
  expect(
    (screen.getByLabelText("Spoken phrase") as HTMLInputElement).value,
  ).toBe("git hub");
  await go("Discard changes");
  expect(screen.queryByText("Unsaved changes")).toBeNull();
});
it("puts the cursor in a mapping it adds, so a long list scrolls to it", async () => {
  view.settings.mappings = [
    {
      phrase: "git hub",
      replacement: "GitHub",
      repository: null,
      enabled: true,
    },
  ] as never;
  render(<App />);
  await openMappings();
  await go("Add mapping");
  const phrases = screen.getAllByLabelText("Spoken phrase");
  expect(phrases).toHaveLength(2);
  expect(document.activeElement).toBe(phrases[1]);
});
it("keeps the page controls out of the list that scrolls", async () => {
  view.settings.mappings = [
    {
      phrase: "git hub",
      replacement: "GitHub",
      repository: null,
      enabled: true,
    },
  ] as never;
  render(<App />);
  await openMappings();
  const list = screen.getByLabelText("Spoken phrase").closest(".scroll")!;
  expect(list).toBeTruthy();
  for (const name of ["Mappings", "Repositories", "Add mapping"])
    expect(list.contains(screen.getByRole("button", { name }))).toBe(false);
  await openSettings();
  const settings = (
    await screen.findByRole("combobox", { name: "Microphone" })
  ).closest(".scroll")!;
  expect(settings).toBeTruthy();
  expect(settings.contains(screen.getByRole("button", { name: "Logs" }))).toBe(
    false,
  );
});
it("keeps the recording and result controls out of the part of Dictation that scrolls", async () => {
  install("tiny.en", "silero-vad");
  view.accessibility = true;
  view.microphone = "granted";
  view.result = suggestionResult(false);
  render(<App />);
  const result = await screen.findByLabelText("Editable result");
  const scroll = result.closest(".scroll")!;
  expect(scroll).toBeTruthy();
  for (const name of ["Copy result", "Start recording"])
    expect(scroll.contains(screen.getByRole("button", { name }))).toBe(false);
});
it("keeps the recording controls above the setup steps that scroll", async () => {
  render(<App />);
  const start = await screen.findByRole("button", { name: "Start recording" });
  expect(start.closest(".scroll")).toBeNull();
  expect(
    screen
      .getByRole("button", { name: "Enable microphone" })
      .closest(".scroll"),
  ).toBeTruthy();
});
it("keeps the profile actions out of the editor that scrolls", async () => {
  view.settings.profiles.push({
    ...view.settings.profiles[0],
    id: "b",
    name: "Second",
  });
  render(<App />);
  await openProfiles();
  fireEvent.click(screen.getByRole("button", { name: /^Second/ }));
  const editor = screen.getByLabelText("Profile name").closest(".scroll")!;
  expect(editor).toBeTruthy();
  for (const name of ["Make active", "Duplicate", "Delete profile"])
    expect(editor.contains(screen.getByRole("button", { name }))).toBe(false);
});
it("starts the editor at the name of a profile it adds", async () => {
  render(<App />);
  await openProfiles();
  for (const [button, name] of [
    ["Duplicate", "Default copy"],
    ["Add profile", "New profile"],
  ]) {
    screen.getByLabelText("Profile name").closest(".scroll")!.scrollTop = 400;
    await go(button);
    const field = screen.getByLabelText("Profile name") as HTMLInputElement;
    expect(field.value).toBe(name);
    expect(document.activeElement).toBe(field);
    expect(field.closest(".scroll")!.scrollTop).toBe(0);
  }
});
it("summarizes each profile where you pick the one to edit", async () => {
  view.settings.profiles.push({
    ...view.settings.profiles[0],
    id: "b",
    name: "Second",
    enhanced: "claude",
    repositories: ["r"],
  });
  render(<App />);
  await openProfiles();
  const list = within(screen.getByRole("group", { name: "Profiles" }));
  expect(
    list.getByText("Tiny (English), Basic only, No repositories"),
  ).toBeTruthy();
  expect(
    list.getByText("Tiny (English), Claude Code, 1 repository"),
  ).toBeTruthy();
});
it("starts each page at its top", async () => {
  render(<App />);
  const main = (
    await screen.findByRole("heading", { level: 1, name: "Dictation" })
  ).closest("main")!;
  for (const path of [
    ["Vocabulary"],
    ["Repositories"],
    ["Settings"],
    ["Logs"],
  ]) {
    main.scrollTop = 300;
    await go(...path);
    expect(main.scrollTop).toBe(0);
  }
});
it("says where the transcript goes only when the assistant is installed", async () => {
  view.settings.profiles[0].enhanced = "codex";
  const first = render(<App />);
  expect(
    await screen.findByText(
      "Codex is not installed, so Basic cleanup runs. Speech and cleanup stay on this device.",
    ),
  ).toBeTruthy();
  expect(screen.queryByText(/goes to OpenAI/)).toBeNull();
  first.unmount();
  view.assistants[1].installed = true;
  render(<App />);
  expect(
    await screen.findByText(
      "Speech stays on this device. The transcript goes to OpenAI.",
    ),
  ).toBeTruthy();
});
it("opens Profiles from the menu bar icon as a part of Dictation", async () => {
  render(<App />);
  await screen.findByRole("heading", { level: 1, name: "Dictation" });
  await go("History");
  act(() => events.openTab?.({ payload: "Profiles" }));
  expect(
    screen.getByRole("heading", { level: 1, name: "Dictation" }),
  ).toBeTruthy();
  expect(screen.getByLabelText("Profile name")).toBeTruthy();
  await go("Dictate");
  expect(screen.getByRole("region", { name: "Recorder" })).toBeTruthy();
});
it("keeps the options of dictation with Dictation and what all of Conch uses in Settings", async () => {
  render(<App />);
  await openOptions();
  for (const name of ["Automatic paste", "Floating indicator"])
    expect(screen.getByRole("checkbox", { name })).toBeTruthy();
  expect(screen.getByRole("combobox", { name: "Activation" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Change shortcut" })).toBeTruthy();
  expect(screen.queryByRole("combobox", { name: "Microphone" })).toBeNull();
  await openSettings();
  expect(screen.getByRole("combobox", { name: "Microphone" })).toBeTruthy();
  expect(screen.getByRole("heading", { name: "Permissions" })).toBeTruthy();
  expect(screen.getByRole("heading", { name: "Updates" })).toBeTruthy();
  expect(
    screen.queryByRole("checkbox", { name: "Automatic paste" }),
  ).toBeNull();
  expect(screen.queryByRole("button", { name: "Change shortcut" })).toBeNull();
});
it("says where the active profile sends the transcript", async () => {
  ready();
  render(<App />);
  expect(
    await screen.findByText("Speech and cleanup stay on this device."),
  ).toBeTruthy();
  view.settings.profiles[0].enhanced = "claude";
  expect(
    await screen.findByText(
      "Speech stays on this device. The transcript goes to Anthropic.",
      {},
      { timeout: 2000 },
    ),
  ).toBeTruthy();
});
it("shows the shortcut and an enabled Start recording button when idle", async () => {
  view.microphone = "granted";
  install("tiny.en", "silero-vad");
  render(<App />);
  const hint = await screen.findByRole("heading", {
    level: 2,
    name: /in any app/,
  });
  expect(hint.textContent).toMatch(/^Hold .+ in any app$/);
  expect(
    (
      screen.getByRole("button", {
        name: "Start recording",
      }) as HTMLButtonElement
    ).disabled,
  ).toBe(false);
});
it("tells the user about the 180 second recording limit before they record", async () => {
  view.microphone = "granted";
  install("tiny.en", "silero-vad");
  render(<App />);
  expect(await screen.findByText(/stop after 180 seconds/i)).toBeTruthy();
});
const suggestionResult = (conflict: boolean) => ({
  raw: "raise max group",
  text: "raise max group",
  basic: "raise max group",
  status: "Prepared locally",
  edits: [],
  suggestions: [
    {
      start: 6,
      end: 15,
      original: "max group",
      conflict,
      candidates: [{ text: "maxGroups", repository: "r", file: "a.ts" }],
    },
  ],
});
it("offers to remember an accepted repository suggestion as a mapping", async () => {
  view.result = suggestionResult(false);
  render(<App />);
  fireEvent.click(
    await screen.findByRole("button", { name: "Accept and always replace" }),
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("accept_always", {
      suggestion: view.result!.suggestions[0],
      candidate: 0,
    }),
  );
});
it("lists a mapping saved by Accept and always replace without leaving a change to save", async () => {
  view.result = suggestionResult(false);
  ipc.mockImplementation(async (name: string) => {
    if (name === "view") return structuredClone(view);
    if (name === "accept_always")
      (view.settings.mappings as unknown[]).push({
        phrase: "max group",
        replacement: "maxGroups",
        repository: "r",
        enabled: true,
      });
    return;
  });
  render(<App />);
  fireEvent.click(
    await screen.findByRole("button", { name: "Accept and always replace" }),
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("accept_always", {
      suggestion: view.result!.suggestions[0],
      candidate: 0,
    }),
  );
  await openMappings();
  const phrase = await screen.findByLabelText("Spoken phrase");
  expect((phrase as HTMLInputElement).value).toBe("max group");
  expect(screen.queryByRole("button", { name: "Save changes" })).toBeNull();
});
it("does not offer to remember a mapping conflict", async () => {
  view.result = suggestionResult(true);
  render(<App />);
  await screen.findByRole("button", { name: "Accept" });
  expect(
    screen.queryByRole("button", { name: "Accept and always replace" }),
  ).toBeNull();
});

const models = () => screen.queryByRole("heading", { name: "Local models" });
it("has no separate list of local models; every download sits beside its menu", async () => {
  install("tiny.en", "silero-vad");
  render(<App />);
  await openProfiles();
  await screen.findByRole("combobox", { name: "Recognition model" });
  expect(models()).toBeNull();
  expect(screen.queryByRole("button", { name: "Download" })).toBeNull();
  await openSettings();
  expect(screen.getByText("Licenses and acknowledgments")).toBeTruthy();
});
it("builds the recognition model menu from the models the view returns", async () => {
  view.models[0].label = "Tiny (from the catalog)";
  view.models[0].note = "Quick";
  view.models.splice(3, 0, {
    id: "extra.en",
    label: "Extra (English)",
    note: "Experimental",
    size: 2_000_000_000,
    engine: "whisper",
    languages: ["en"],
    english_variant: null,
    ready: false,
  });
  render(<App />);
  await openProfiles();
  const menu = (await screen.findByRole("combobox", {
    name: "Recognition model",
  })) as HTMLSelectElement;
  expect(Array.from(menu.options).map((option) => option.textContent)).toEqual([
    "Tiny (from the catalog) - 77.7 MB - Quick",
    "Base (English) - 148.0 MB - Balanced",
    "Small (English) - 487.6 MB - Accurate",
    "Extra (English) - 2000.0 MB - Experimental",
    "Large Turbo (multilingual) - 574.0 MB - Most accurate",
  ]);
  fireEvent.change(menu, { target: { value: "extra.en" } });
  expect(
    screen.getByRole("button", { name: "Download Extra (English), 2000.0 MB" }),
  ).toBeTruthy();
});
const menuOptions = (name: string) =>
  Array.from(
    (screen.getByRole("combobox", { name }) as HTMLSelectElement).options,
  );
it("lists Auto-detect first, then English, then every other language by name", async () => {
  render(<App />);
  await openProfiles();
  const menu = (await screen.findByRole("combobox", {
    name: "Language",
  })) as HTMLSelectElement;
  expect(menu.value).toBe("en");
  expect(menuOptions("Language").map((option) => option.textContent)).toEqual([
    "Auto-detect",
    "English",
    "Cantonese",
    "Chinese",
    "French",
    "German",
  ]);
  expect(menuOptions("Language").map((option) => option.value)).toEqual([
    "auto",
    "en",
    "yue",
    "zh",
    "fr",
    "de",
  ]);
  expect(menuOptions("Language").every((option) => !option.disabled)).toBe(
    true,
  );
});
it("offers Auto-detect only while a multilingual model exists", async () => {
  view.models = view.models.filter(
    (model) => model.engine !== "whisper" || model.languages.length === 1,
  );
  render(<App />);
  await openProfiles();
  await screen.findByRole("combobox", { name: "Language" });
  expect(menuOptions("Language").map((option) => option.value)).not.toContain(
    "auto",
  );
});
it("switches an English-only model to Small when Auto-detect is chosen and keeps a multilingual one", async () => {
  render(<App />);
  await openProfiles();
  await chooseLanguage("auto");
  expect(
    menuOptions("Recognition model").map((option) => option.value),
  ).toEqual(["tiny", "base", "small", "large-v3-turbo"]);
  expect(
    (
      screen.getByRole("combobox", {
        name: "Recognition model",
      }) as HTMLSelectElement
    ).value,
  ).toBe("small");
  fireEvent.change(
    screen.getByRole("combobox", { name: "Recognition model" }),
    {
      target: { value: "base" },
    },
  );
  await chooseLanguage("fr");
  await chooseLanguage("auto");
  expect(
    (
      screen.getByRole("combobox", {
        name: "Recognition model",
      }) as HTMLSelectElement
    ).value,
  ).toBe("base");
  const saved = await savedSettings();
  expect(saved.profiles[0].language).toBe("auto");
  expect(saved.profiles[0].recognizer).toBe("base");
});
it("chooses Auto-detect on the setup card and saves it with a multilingual model at once", async () => {
  render(<App />);
  fireEvent.change(await screen.findByRole("combobox", { name: "Language" }), {
    target: { value: "auto" },
  });
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: profileWith({ language: "auto", recognizer: "small" }),
    }),
  );
});
it("swaps multilingual Tiny, Base, or Small for its English-only variant when English is chosen", async () => {
  view.settings.profiles[0].language = "fr";
  view.settings.profiles[0].recognizer = "base";
  render(<App />);
  await openProfiles();
  await chooseLanguage("en");
  expect(
    menuOptions("Recognition model").map((option) => option.value),
  ).toEqual(["tiny.en", "base.en", "small.en", "large-v3-turbo"]);
  const saved = await savedSettings();
  expect(saved.profiles[0].language).toBe("en");
  expect(saved.profiles[0].recognizer).toBe("base.en");
});
it("chooses English on the setup card and saves the English-only variant of the multilingual model at once", async () => {
  view.settings.profiles[0].language = "fr";
  view.settings.profiles[0].recognizer = "tiny";
  render(<App />);
  fireEvent.change(await screen.findByRole("combobox", { name: "Language" }), {
    target: { value: "en" },
  });
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: profileWith({ language: "en", recognizer: "tiny.en" }),
    }),
  );
});
it("shows only the models offered for the chosen language and switches an unsupported model to Small", async () => {
  render(<App />);
  await openProfiles();
  fireEvent.change(await screen.findByRole("combobox", { name: "Language" }), {
    target: { value: "fr" },
  });
  expect(
    menuOptions("Recognition model").map((option) => option.value),
  ).toEqual(["tiny", "base", "small", "large-v3-turbo"]);
  expect(
    (
      screen.getByRole("combobox", {
        name: "Recognition model",
      }) as HTMLSelectElement
    ).value,
  ).toBe("small");
});
const tokens = () =>
  screen.getByLabelText("Hesitation tokens") as HTMLInputElement;
const wordLanguage = () =>
  screen.getByRole("combobox", { name: "Language" }) as HTMLSelectElement;
const chooseLanguage = async (code: string) =>
  fireEvent.change(await screen.findByRole("combobox", { name: "Language" }), {
    target: { value: code },
  });
it("edits the hesitation tokens of one language and keeps the other lists", async () => {
  render(<App />);
  await openWords();
  expect(wordLanguage().value).toBe("en");
  expect(tokens().value).toBe("um,uh");
  fireEvent.change(wordLanguage(), { target: { value: "fr" } });
  expect(tokens().value).toBe("");
  fireEvent.change(tokens(), { target: { value: "euh,ben" } });
  fireEvent.change(wordLanguage(), { target: { value: "en" } });
  expect(tokens().value).toBe("um,uh");
  fireEvent.change(wordLanguage(), { target: { value: "fr" } });
  expect(tokens().value).toBe("euh,ben");
  const saved = await savedSettings();
  expect(saved.cleanup.fillers).toEqual({
    en: ["um", "uh"],
    fr: ["euh", "ben"],
  });
});
it("opens the hesitation tokens at the active profile's language", async () => {
  view.settings.profiles[0].language = "fr";
  view.settings.profiles[0].recognizer = "small";
  render(<App />);
  await openWords();
  expect(wordLanguage().value).toBe("fr");
});
it("shows Auto-detect in the Language menu when that is the saved language", async () => {
  view.settings.profiles[0].language = "auto";
  view.settings.profiles[0].recognizer = "small";
  render(<App />);
  await openProfiles();
  const menu = (await screen.findByRole("combobox", {
    name: "Language",
  })) as HTMLSelectElement;
  expect(menu.value).toBe("auto");
  expect(menu.selectedOptions[0].textContent).toBe("Auto-detect");
  expect(Array.from(menu.options).map((option) => option.value)).toEqual([
    "auto",
    "en",
    "yue",
    "zh",
    "fr",
    "de",
  ]);
  fireEvent.change(menu, { target: { value: "fr" } });
  expect(menu.value).toBe("fr");
  expect(Array.from(menu.options).map((option) => option.value)).toContain(
    "auto",
  );
});
it("warns that Auto-detect is less reliable for short recordings and says the start of a recording sets the language", async () => {
  render(<App />);
  await openProfiles();
  await screen.findByRole("combobox", { name: "Language" });
  expect(screen.queryByText(/auto-detect is less reliable/i)).toBeNull();
  await chooseLanguage("auto");
  expect(
    screen.getByText(
      /auto-detect is less reliable for recordings under a few seconds.*language Conch hears first/i,
    ),
  ).toBeTruthy();
  await chooseLanguage("fr");
  expect(screen.queryByText(/auto-detect is less reliable/i)).toBeNull();
});
it("says that Auto-detect removes no hesitation tokens and still edits each language's list", async () => {
  view.settings.profiles[0].language = "auto";
  view.settings.profiles[0].recognizer = "small";
  render(<App />);
  await openWords();
  expect(wordLanguage().value).toBe("en");
  expect(
    Array.from(wordLanguage().options).map((option) => option.value),
  ).not.toContain("auto");
  expect(tokens().disabled).toBe(false);
  expect(tokens().value).toBe("um,uh");
  expect(screen.getByText(/auto-detect removes none/i)).toBeTruthy();
});
it("says that managed S1-mini cleanup and spelled-letter matching are English only", async () => {
  render(<App />);
  await openProfiles();
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Enhanced cleanup" }),
    { target: { value: "managed" } },
  );
  expect(screen.queryByText(/supports English only/i)).toBeNull();
  expect(screen.queryByText(/spelled-letter matching/i)).toBeNull();
  await chooseLanguage("fr");
  expect(
    screen.getByText(/managed s1-mini supports english only.*basic cleanup/i),
  ).toBeTruthy();
  expect(
    screen.getByText(/spelled-letter matching.*english only/i),
  ).toBeTruthy();
  await chooseLanguage("en");
  expect(screen.queryByText(/supports English only/i)).toBeNull();
  expect(screen.queryByText(/spelled-letter matching/i)).toBeNull();
});
it("explains the Basic cleanup fallback for Auto-detect when managed cleanup is chosen", async () => {
  view.settings.profiles[0].language = "auto";
  view.settings.profiles[0].recognizer = "small";
  view.settings.profiles[0].enhanced = "managed";
  render(<App />);
  await openProfiles();
  expect(
    await screen.findByText(/managed s1-mini supports english only/i),
  ).toBeTruthy();
});
it("switches to Large Turbo for Cantonese, the only model that has it", async () => {
  view.settings.profiles[0].recognizer = "small";
  render(<App />);
  await openProfiles();
  fireEvent.change(await screen.findByRole("combobox", { name: "Language" }), {
    target: { value: "yue" },
  });
  expect(
    menuOptions("Recognition model").map((option) => option.value),
  ).toEqual(["large-v3-turbo"]);
  expect(
    (
      screen.getByRole("combobox", {
        name: "Recognition model",
      }) as HTMLSelectElement
    ).value,
  ).toBe("large-v3-turbo");
});
it("keeps a valid language and model pair when the setup card saves a model while Settings holds an unsaved language", async () => {
  render(<App />);
  await openProfiles();
  fireEvent.change(await screen.findByRole("combobox", { name: "Language" }), {
    target: { value: "fr" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Dictation" }));
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Recognition model" }),
    { target: { value: "base.en" } },
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: profileWith({ language: "en", recognizer: "base.en" }),
    }),
  );
  await openProfiles();
  expect(
    (screen.getByRole("combobox", { name: "Language" }) as HTMLSelectElement)
      .value,
  ).toBe("fr");
  const model = screen.getByRole("combobox", {
    name: "Recognition model",
  }) as HTMLSelectElement;
  expect(Array.from(model.options).map((option) => option.value)).toContain(
    model.value,
  );
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  const saves = () =>
    ipc.mock.calls.filter(([name]) => name === "save_settings");
  await waitFor(() => expect(saves()).toHaveLength(2));
  const saved = saves()[1][1].settings as typeof view.settings;
  expect(saved.profiles[0].language).toBe("fr");
  expect(saved.profiles[0].recognizer).toBe("small");
});
it("keeps the model when it supports the new language and saves the language with it", async () => {
  view.settings.profiles[0].language = "fr";
  view.settings.profiles[0].recognizer = "base";
  render(<App />);
  await openProfiles();
  fireEvent.change(await screen.findByRole("combobox", { name: "Language" }), {
    target: { value: "de" },
  });
  expect(
    (
      screen.getByRole("combobox", {
        name: "Recognition model",
      }) as HTMLSelectElement
    ).value,
  ).toBe("base");
  const saved = await savedSettings();
  expect(saved.profiles[0].language).toBe("de");
  expect(saved.profiles[0].recognizer).toBe("base");
});
it("switches to Small (English) when the language returns to English and the model lacks it", async () => {
  view.models.find((model) => model.id === "tiny.en")!.languages = ["fr"];
  render(<App />);
  await openProfiles();
  fireEvent.change(await screen.findByRole("combobox", { name: "Language" }), {
    target: { value: "fr" },
  });
  fireEvent.change(screen.getByRole("combobox", { name: "Language" }), {
    target: { value: "en" },
  });
  expect(
    (
      screen.getByRole("combobox", {
        name: "Recognition model",
      }) as HTMLSelectElement
    ).value,
  ).toBe("small.en");
});
it("chooses the language on the setup card and saves it with its model at once", async () => {
  render(<App />);
  fireEvent.change(await screen.findByRole("combobox", { name: "Language" }), {
    target: { value: "fr" },
  });
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", {
      before: expect.anything(),
      settings: profileWith({ language: "fr", recognizer: "small" }),
    }),
  );
  expect(
    await screen.findByRole("button", {
      name: "Download Small (multilingual), 487.6 MB",
    }),
  ).toBeTruthy();
});
it("marks installed recognition models in the menu and confirms the selected one is installed", async () => {
  install("tiny.en", "base.en", "silero-vad");
  render(<App />);
  await openProfiles();
  const menu = (await screen.findByRole("combobox", {
    name: "Recognition model",
  })) as HTMLSelectElement;
  expect(Array.from(menu.options).map((option) => option.textContent)).toEqual([
    "Tiny (English) - Installed - Fastest",
    "Base (English) - Installed - Balanced",
    "Small (English) - 487.6 MB - Accurate",
    "Large Turbo (multilingual) - 574.0 MB - Most accurate",
  ]);
  expect(
    screen.getByText(
      "Tiny (English) is installed. Speech stays on this device.",
    ),
  ).toBeTruthy();
  fireEvent.change(menu, { target: { value: "small.en" } });
  expect(screen.queryByText(/Small \(English\) is installed/)).toBeNull();
  expect(
    screen.getByRole("button", { name: "Download Small (English), 487.6 MB" }),
  ).toBeTruthy();
});
it("shows download progress next to the model menu and then confirms the install", async () => {
  install("tiny.en", "silero-vad");
  let release = () => {};
  holdDownload = new Promise((resolve) => (release = resolve));
  render(<App />);
  await openProfiles();
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Recognition model" }),
    { target: { value: "small.en" } },
  );
  fireEvent.click(
    await screen.findByRole("button", {
      name: "Download Small (English), 487.6 MB",
    }),
  );
  const bar = await screen.findByRole("progressbar", {
    name: "Download progress",
  });
  expect(bar.hasAttribute("aria-valuenow")).toBe(false);
  await waitFor(() => expect(events.progress).not.toBeNull());
  act(() => events.progress?.({ payload: [50, 100] }));
  expect(
    (await screen.findByRole("progressbar")).getAttribute("aria-valuenow"),
  ).toBe("50");
  expect(screen.getByText("Downloading Small (English), 50%")).toBeTruthy();
  expect(
    (
      screen.getByRole("combobox", {
        name: "Recognition model",
      }) as HTMLSelectElement
    ).disabled,
  ).toBe(true);
  release();
  expect(
    await screen.findByText(
      "Small (English) is installed. Speech stays on this device.",
    ),
  ).toBeTruthy();
  expect(screen.queryByRole("progressbar")).toBeNull();
});
it("shows S1-mini progress and its installed state under Enhanced cleanup", async () => {
  holdDownload = new Promise(() => {});
  render(<App />);
  await openProfiles();
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Enhanced cleanup" }),
    { target: { value: "managed" } },
  );
  fireEvent.click(
    await screen.findByRole("button", {
      name: "Download S1-mini by Superwhisper, 484.2 MB",
    }),
  );
  expect(
    await screen.findByText("Downloading S1-mini by Superwhisper"),
  ).toBeTruthy();
});
it("confirms S1-mini is installed once Managed cleanup is chosen", async () => {
  install("s1-mini");
  render(<App />);
  await openProfiles();
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Enhanced cleanup" }),
    { target: { value: "managed" } },
  );
  expect(
    await screen.findByText("S1-mini by Superwhisper is installed."),
  ).toBeTruthy();
});
it("tells a copy with the recognizer but no voice detection that one small download is missing", async () => {
  install("tiny.en");
  render(<App />);
  await openProfiles();
  expect(
    await screen.findByRole("button", {
      name: "Download Voice detection (Silero), 0.9 MB",
    }),
  ).toBeTruthy();
  expect(screen.queryByText(/Tiny \(English\) is installed/)).toBeNull();
});
const twoProfiles = () => {
  view.settings.repositories = [
    { id: "r1", root: "/work/conch", exclusions: [] },
    { id: "r2", root: "/work/homelab", exclusions: [] },
  ];
  view.settings.profiles.push({
    id: "code",
    name: "conch",
    language: "en",
    recognizer: "tiny.en",
    enhanced: "disabled",
    repositories: ["r1"],
    auto_accept: true,
  });
  view.settings.active_profile = "code";
};
const ready = () => {
  view.microphone = "granted";
  view.accessibility = true;
  install("tiny.en", "silero-vad");
};
it("shows the repository chips without a profile switcher while there is one profile", async () => {
  ready();
  view.settings.repositories = [
    { id: "r1", root: "/work/conch", exclusions: [] },
  ];
  render(<App />);
  expect(await screen.findByLabelText("Repository context")).toBeTruthy();
  expect(screen.getByRole("checkbox", { name: "conch" })).toBeTruthy();
  expect(screen.queryByRole("combobox", { name: "Active profile" })).toBeNull();
});
it("switches the profile from the Dictation page at once and shows its repositories", async () => {
  ready();
  twoProfiles();
  render(<App />);
  const menu = (await screen.findByRole("combobox", {
    name: "Active profile",
  })) as HTMLSelectElement;
  expect(Array.from(menu.options).map((o) => o.textContent)).toEqual([
    "Default",
    "conch",
  ]);
  expect(menu.value).toBe("code");
  expect(
    screen.getByText(/Tiny \(English\), Basic only, 1 repository/),
  ).toBeTruthy();
  const conch = screen.getByRole("checkbox", {
    name: "conch",
  }) as HTMLInputElement;
  expect(conch.checked).toBe(true);
  fireEvent.change(menu, { target: { value: "default" } });
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("choose_profile", { id: "default" }),
  );
});
it("saves a repository chip to the active profile only", async () => {
  ready();
  twoProfiles();
  render(<App />);
  fireEvent.click(await screen.findByRole("checkbox", { name: "homelab" }));
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", expect.anything()),
  );
  const saved = ipc.mock.calls.find(([name]) => name === "save_settings")![1]
    .settings as typeof view.settings;
  expect(saved.profiles.map((p) => p.repositories)).toEqual([[], ["r1", "r2"]]);
});
it("adds, renames, activates, and deletes profiles on the Profiles page", async () => {
  render(<App />);
  await openProfiles();
  expect(screen.queryByRole("button", { name: "Delete profile" })).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Add profile" }));
  fireEvent.change(screen.getByLabelText("Profile name"), {
    target: { value: "Writing" },
  });
  fireEvent.change(screen.getByRole("combobox", { name: "Enhanced cleanup" }), {
    target: { value: "managed" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Make active" }));
  const list = screen.getByRole("group", { name: "Profiles" });
  const shown = () =>
    within(list)
      .getAllByRole("button")
      .map((b) => [
        b.querySelector("b")!.textContent,
        within(b).queryByText("Active") !== null,
        b.getAttribute("aria-pressed"),
      ]);
  expect(shown()).toEqual([
    ["Default", false, "false"],
    ["Writing", true, "true"],
  ]);
  const saved = await savedSettings();
  expect(saved.profiles.map((p) => [p.name, p.enhanced])).toEqual([
    ["Default", "disabled"],
    ["Writing", "managed"],
  ]);
  expect(saved.active_profile).toBe(saved.profiles[1].id);
  fireEvent.click(screen.getByRole("button", { name: "Delete profile" }));
  expect(shown()).toEqual([["Default", true, "true"]]);
});
it("keeps recognition, Enhanced cleanup, and Auto-accept off the Settings page", async () => {
  render(<App />);
  await openSettings();
  await screen.findByRole("combobox", { name: "Microphone" });
  expect(
    screen.queryByRole("combobox", { name: "Recognition model" }),
  ).toBeNull();
  expect(
    screen.queryByRole("combobox", { name: "Enhanced cleanup" }),
  ).toBeNull();
  expect(
    screen.queryByRole("checkbox", {
      name: "Auto-accept repository suggestions",
    }),
  ).toBeNull();
  expect(screen.queryByText(/moved to profiles/i)).toBeNull();
});
it("gives a new repository to the active profile only", async () => {
  twoProfiles();
  render(<App />);
  await openRepositories();
  fireEvent.click(screen.getByRole("button", { name: "Enter a path instead" }));
  fireEvent.change(screen.getByLabelText("Repository path"), {
    target: { value: "/work/skills" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Add path" }));
  const saved = await savedSettings();
  const added = saved.repositories.find((r) => r.root === "/work/skills")!.id;
  expect(saved.profiles[0].repositories).toEqual([]);
  expect(saved.profiles[1].repositories).toEqual(["r1", added]);
});
it("saves a model picked on the setup card to the active profile", async () => {
  twoProfiles();
  view.settings.profiles[1].recognizer = "base.en";
  render(<App />);
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Recognition model" }),
    { target: { value: "small.en" } },
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", expect.anything()),
  );
  const saved = ipc.mock.calls.find(([name]) => name === "save_settings")![1]
    .settings as typeof view.settings;
  expect(saved.profiles.map((p) => p.recognizer)).toEqual([
    "tiny.en",
    "small.en",
  ]);
});
it("follows a profile switched from the menu bar, so a new repository joins that profile", async () => {
  twoProfiles();
  view.settings.active_profile = "default";
  render(<App />);
  await openRepositories();
  view.settings.active_profile = "code";
  await act(async () => {
    await new Promise((resolve) => setTimeout(resolve, 800));
  });
  fireEvent.click(screen.getByRole("button", { name: "Enter a path instead" }));
  fireEvent.change(screen.getByLabelText("Repository path"), {
    target: { value: "/work/skills" },
  });
  fireEvent.click(screen.getByRole("button", { name: "Add path" }));
  const saved = await savedSettings();
  expect(saved.active_profile).toBe("code");
  expect(saved.profiles[0].repositories).toEqual([]);
  expect(saved.profiles[1].repositories).toHaveLength(2);
});
it("saves a setup card choice to the saved active profile while the draft makes another active", async () => {
  twoProfiles();
  view.settings.active_profile = "default";
  render(<App />);
  await openProfiles();
  fireEvent.click(
    within(await screen.findByRole("group", { name: "Profiles" })).getAllByRole(
      "button",
    )[1],
  );
  fireEvent.click(screen.getByRole("button", { name: "Make active" }));
  fireEvent.click(screen.getByRole("button", { name: "Dictation" }));
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Recognition model" }),
    { target: { value: "small.en" } },
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("save_settings", expect.anything()),
  );
  const first = ipc.mock.calls.find(([name]) => name === "save_settings")![1]
    .settings as typeof view.settings;
  expect(first.profiles.map((p) => p.recognizer)).toEqual([
    "small.en",
    "tiny.en",
  ]);
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await waitFor(() =>
    expect(
      ipc.mock.calls.filter(([name]) => name === "save_settings"),
    ).toHaveLength(2),
  );
  const second = ipc.mock.calls.filter(
    ([name]) => name === "save_settings",
  )[1][1].settings as typeof view.settings;
  expect(second.profiles.map((p) => p.recognizer)).toEqual([
    "small.en",
    "tiny.en",
  ]);
  expect(second.active_profile).toBe("code");
});
it("keeps the profile switcher on the Dictation page while the active profile's model is missing", async () => {
  twoProfiles();
  view.microphone = "granted";
  view.settings.profiles[1].recognizer = "base.en";
  install("tiny.en", "silero-vad");
  render(<App />);
  const menu = (await screen.findByRole("combobox", {
    name: "Active profile",
  })) as HTMLSelectElement;
  expect(menu.options).toHaveLength(2);
});
const viewCalls = () =>
  ipc.mock.calls.filter(([name]) => name === "view").length;
const setHidden = (hidden: boolean) => {
  Object.defineProperty(document, "hidden", {
    configurable: true,
    get: () => hidden,
  });
  document.dispatchEvent(new Event("visibilitychange"));
};
it("asks for the view less often while the window is hidden and at once when it is shown again", async () => {
  render(<App />);
  await screen.findByRole("button", { name: "Start recording" });
  try {
    setHidden(true);
    const hidden = viewCalls();
    await new Promise((resolve) => setTimeout(resolve, 1600));
    expect(viewCalls()).toBe(hidden);
    setHidden(false);
    await waitFor(() => expect(viewCalls()).toBe(hidden + 1));
  } finally {
    setHidden(false);
  }
});
it("does not render again when a poll returns the view already on screen", async () => {
  let commits = 0;
  render(
    <Profiler id="app" onRender={() => (commits += 1)}>
      <App />
    </Profiler>,
  );
  await screen.findByRole("button", { name: "Start recording" });
  const polls = viewCalls();
  const shown = commits;
  await waitFor(() => expect(viewCalls()).toBeGreaterThanOrEqual(polls + 2), {
    timeout: 3000,
  });
  expect(commits).toBe(shown);
  // A changed view still reaches the screen.
  view.error = "Index refresh failed";
  expect(await screen.findByText(/Index refresh failed/)).toBeTruthy();
});
const savesOf = () =>
  ipc.mock.calls
    .filter(([name]) => name === "save_settings")
    .map(([, args]) => args.settings as typeof view.settings);
const addPath = (root: string) => {
  fireEvent.click(screen.getByRole("button", { name: "Enter a path instead" }));
  fireEvent.change(screen.getByLabelText("Repository path"), {
    target: { value: root },
  });
  fireEvent.click(screen.getByRole("button", { name: "Add path" }));
};
const goTo = (page: string) =>
  fireEvent.click(
    within(screen.getByRole("navigation", { name: "Pages" })).getByRole(
      "button",
      { name: page },
    ),
  );
it("keeps an unsaved Make active when a repository chip is saved", async () => {
  ready();
  twoProfiles();
  view.settings.active_profile = "default";
  render(<App />);
  await openProfiles();
  fireEvent.click(
    within(await screen.findByRole("group", { name: "Profiles" })).getAllByRole(
      "button",
    )[1],
  );
  fireEvent.click(screen.getByRole("button", { name: "Make active" }));
  goTo("Dictation");
  fireEvent.click(await screen.findByRole("checkbox", { name: "homelab" }));
  await waitFor(() => expect(savesOf()).toHaveLength(1));
  expect(savesOf()[0].active_profile).toBe("default");
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(savesOf()).toHaveLength(2));
  expect(savesOf()[1].active_profile).toBe("code");
  expect(savesOf()[1].profiles.map((p) => p.repositories)).toEqual([
    ["r2"],
    ["r1"],
  ]);
});
it("keeps an unsaved repository in the active profile when a repository chip is saved", async () => {
  ready();
  twoProfiles();
  render(<App />);
  await openRepositories();
  addPath("/work/skills");
  goTo("Dictation");
  fireEvent.click(await screen.findByRole("checkbox", { name: "homelab" }));
  await waitFor(() => expect(savesOf()).toHaveLength(1));
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(savesOf()).toHaveLength(2));
  const added = savesOf()[1].repositories.find(
    (r) => r.root === "/work/skills",
  )!.id;
  expect([...savesOf()[1].profiles[1].repositories].sort()).toEqual(
    ["r1", "r2", added].sort(),
  );
});
it("keeps edits made while a save is running, even when a poll answers first", async () => {
  let finish = () => {};
  const reply = ipc.getMockImplementation()!;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      const value = await reply(name, args);
      // The backend has stored the settings but has not answered yet.
      if (name === "save_settings")
        await new Promise<void>((resolve) => (finish = resolve));
      return value;
    },
  );
  (view.settings.mappings as unknown[]).push({
    phrase: "git hub",
    replacement: "GitHub",
    repository: null,
    enabled: true,
  });
  render(<App />);
  await openMappings();
  const replacement = () =>
    screen.getByLabelText("Replacement") as HTMLInputElement;
  fireEvent.change(replacement(), { target: { value: "GitHub.com" } });
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await waitFor(() => expect(savesOf()).toHaveLength(1));
  fireEvent.change(replacement(), { target: { value: "GitHub Inc" } });
  const polls = viewCalls();
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  await waitFor(() => expect(viewCalls()).toBeGreaterThan(polls));
  await act(async () => finish());
  await screen.findByText("Settings saved");
  expect(replacement().value).toBe("GitHub Inc");
  expect(saveButton().disabled).toBe(false);
});
it("ignores a view asked for before a save when it answers after it", async () => {
  render(<App />);
  await openOptions();
  const reply = ipc.getMockImplementation()!;
  let answer = () => {};
  let hold = true;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      const value = await reply(name, args);
      if (name === "view" && hold) {
        hold = false;
        await new Promise<void>((resolve) => (answer = resolve));
      }
      return value;
    },
  );
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  await waitFor(() => expect(hold).toBe(false));
  fireEvent.click(screen.getByRole("checkbox", { name: "Automatic paste" }));
  fireEvent.click(await screen.findByRole("button", { name: "Save changes" }));
  await screen.findByText("Settings saved");
  const paste = () =>
    (
      screen.getByRole("checkbox", {
        name: "Automatic paste",
      }) as HTMLInputElement
    ).checked;
  expect(paste()).toBe(false);
  await act(async () => answer());
  expect(paste()).toBe(false);
  expect(screen.queryByRole("button", { name: "Save changes" })).toBeNull();
});
it("does not bring back a mapping deleted in the draft when Accept and always replace saves another", async () => {
  view.result = suggestionResult(false);
  (view.settings.mappings as unknown[]).push({
    phrase: "git hub",
    replacement: "GitHub",
    repository: null,
    enabled: true,
  });
  const reply = ipc.getMockImplementation()!;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "accept_always")
        (view.settings.mappings as unknown[]).push({
          phrase: "max group",
          replacement: "maxGroups",
          repository: null,
          enabled: true,
        });
      return reply(name, args);
    },
  );
  render(<App />);
  await openMappings();
  fireEvent.click(screen.getByRole("button", { name: "Remove mapping" }));
  goTo("Dictation");
  fireEvent.click(
    await screen.findByRole("button", { name: "Accept and always replace" }),
  );
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("accept_always", expect.anything()),
  );
  await openMappings();
  await waitFor(() =>
    expect(
      screen
        .getAllByLabelText("Spoken phrase")
        .map((input) => (input as HTMLInputElement).value),
    ).toEqual(["max group"]),
  );
});
/** Holds the next answer to `name` after the fake backend has carried it out. */
const hold = (name: string) => {
  const reply = ipc.getMockImplementation()!;
  let open = () => {};
  const gate = new Promise<void>((resolve) => (open = resolve));
  let reached = false;
  ipc.mockImplementation(
    async (called: string, args?: Record<string, unknown>) => {
      const value = await reply(called, args);
      if (called === name && !reached) {
        reached = true;
        await gate;
      }
      return value;
    },
  );
  return {
    reached: () => waitFor(() => expect(reached).toBe(true)),
    answer: () => act(async () => open()),
  };
};
const settled = () =>
  act(() => new Promise((resolve) => setTimeout(resolve, 30)));
const stored = () => view.settings;
const toggleOf = (name: string) =>
  screen.getByRole("checkbox", { name }) as HTMLInputElement;
const turnOffPaste = async () => {
  await openOptions();
  fireEvent.click(
    await screen.findByRole("checkbox", { name: "Automatic paste" }),
  );
};
const saveButton = () =>
  screen.getByRole("button", { name: "Save changes" }) as HTMLButtonElement;
const save = () => fireEvent.click(saveButton());
it("applies a chip to the profile it was shown for when a save makes another one active", async () => {
  ready();
  twoProfiles();
  view.settings.active_profile = "default";
  render(<App />);
  await openProfiles();
  fireEvent.click(
    within(await screen.findByRole("group", { name: "Profiles" })).getAllByRole(
      "button",
    )[1],
  );
  fireEvent.click(screen.getByRole("button", { name: "Make active" }));
  goTo("Dictation");
  const first = hold("save_settings");
  save();
  await first.reached();
  fireEvent.click(toggleOf("homelab"));
  await first.answer();
  await settled();
  expect(stored().active_profile).toBe("code");
  expect(stored().profiles.map((p) => p.repositories)).toEqual([
    ["r2"],
    ["r1"],
  ]);
});
it("offers no Discard changes while those changes are being saved", async () => {
  render(<App />);
  await turnOffPaste();
  const first = hold("save_settings");
  save();
  await first.reached();
  for (const name of ["Discard changes", "Save changes"])
    expect(
      (screen.getByRole("button", { name }) as HTMLButtonElement).disabled,
    ).toBe(true);
  await first.answer();
  await settled();
  expect(stored().auto_paste).toBe(false);
  expect(toggleOf("Automatic paste").checked).toBe(false);
  fireEvent.click(toggleOf("Automatic paste"));
  fireEvent.click(screen.getByRole("button", { name: "Discard changes" }));
  expect(toggleOf("Automatic paste").checked).toBe(false);
});
it("keeps a saved chip when the refresh after it fails", async () => {
  ready();
  twoProfiles();
  render(<App />);
  await turnOffPaste();
  goTo("Dictation");
  await screen.findByRole("checkbox", { name: "homelab" });
  const reply = ipc.getMockImplementation()!;
  let fail = false;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "view" && fail) {
        fail = false;
        throw "The database is busy";
      }
      if (name === "save_settings") fail = savesOf().length === 1;
      return reply(name, args);
    },
  );
  fireEvent.click(toggleOf("homelab"));
  await screen.findByText(/The database is busy/);
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  await waitFor(() => expect(toggleOf("homelab").checked).toBe(true));
  save();
  await waitFor(() => expect(savesOf()).toHaveLength(2));
  await settled();
  expect(stored().auto_paste).toBe(false);
  expect(stored().profiles[1].repositories).toEqual(["r1", "r2"]);
});
it("has nothing to save when a profile holds the saved repositories in another order", async () => {
  ready();
  twoProfiles();
  view.settings.profiles[1].repositories = ["r1", "r2"];
  render(<App />);
  await openProfiles();
  fireEvent.click(
    within(await screen.findByRole("group", { name: "Profiles" })).getAllByRole(
      "button",
    )[1],
  );
  fireEvent.click(await screen.findByRole("checkbox", { name: "conch" }));
  expect(screen.getByRole("button", { name: "Save changes" })).toBeTruthy();
  fireEvent.click(screen.getByRole("checkbox", { name: "conch" }));
  expect(screen.queryByRole("button", { name: "Save changes" })).toBeNull();
});
it("saves both of two chips clicked before the first is saved", async () => {
  ready();
  twoProfiles();
  view.settings.profiles[1].repositories = [];
  render(<App />);
  const first = hold("save_settings");
  fireEvent.click(await screen.findByRole("checkbox", { name: "homelab" }));
  fireEvent.click(toggleOf("conch"));
  await first.reached();
  await first.answer();
  await settled();
  expect([...stored().profiles[1].repositories].sort()).toEqual(["r1", "r2"]);
});
it("keeps a model chosen on Profiles while one chosen on the setup card is being saved", async () => {
  render(<App />);
  const first = hold("save_settings");
  fireEvent.change(
    await screen.findByRole("combobox", { name: "Recognition model" }),
    { target: { value: "base.en" } },
  );
  await first.reached();
  await openProfiles();
  const model = () =>
    screen.getByRole("combobox", {
      name: "Recognition model",
    }) as HTMLSelectElement;
  fireEvent.change(model(), { target: { value: "small.en" } });
  await first.answer();
  await settled();
  expect(stored().profiles[0].recognizer).toBe("base.en");
  expect(model().value).toBe("small.en");
  expect(screen.getByRole("button", { name: "Save changes" })).toBeTruthy();
});
it("takes back a chip that could not be saved and says why", async () => {
  ready();
  twoProfiles();
  render(<App />);
  const chip = await screen.findByRole("checkbox", { name: "homelab" });
  const reply = ipc.getMockImplementation()!;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "save_settings") throw "Cannot save settings";
      return reply(name, args);
    },
  );
  fireEvent.click(chip);
  expect(await screen.findByText(/Cannot save settings/)).toBeTruthy();
  await waitFor(() => expect(toggleOf("homelab").checked).toBe(false));
  expect(screen.queryByRole("button", { name: "Save changes" })).toBeNull();
});
it("keeps a draft that could not be saved, so it can be saved again", async () => {
  render(<App />);
  await turnOffPaste();
  const reply = ipc.getMockImplementation()!;
  let refuse = true;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "save_settings" && refuse) throw "Cannot save settings";
      return reply(name, args);
    },
  );
  save();
  expect(await screen.findByText(/Cannot save settings/)).toBeTruthy();
  expect(toggleOf("Automatic paste").checked).toBe(false);
  refuse = false;
  await settled();
  save();
  await waitFor(() => expect(stored().auto_paste).toBe(false));
});

/** Makes `name` fail until the returned function is called. */
const refuse = (name: string) => {
  const reply = ipc.getMockImplementation()!;
  let on = true;
  ipc.mockImplementation(
    async (called: string, args?: Record<string, unknown>) => {
      if (called === name && on) throw "Cannot save settings";
      return reply(called, args);
    },
  );
  return () => (on = false);
};
const modelChoice = () =>
  screen.getByRole("combobox", {
    name: "Recognition model",
  }) as HTMLSelectElement;
const pick = (value: string) =>
  fireEvent.change(modelChoice(), { target: { value } });
it("keeps a profile switched from the menu bar during a save", async () => {
  ready();
  twoProfiles();
  render(<App />);
  await turnOffPaste();
  // The menu bar switches the profile after the window last read the settings.
  view.settings = { ...view.settings, active_profile: "default" };
  save();
  await settled();
  await screen.findByText("Settings saved");
  expect(stored().auto_paste).toBe(false);
  expect(stored().active_profile).toBe("default");
});

it("saves the draft as it was at the click while a chip is being saved", async () => {
  ready();
  twoProfiles();
  render(<App />);
  await turnOffPaste();
  goTo("Dictation");
  const chip = hold("save_settings");
  fireEvent.click(await screen.findByRole("checkbox", { name: "homelab" }));
  await chip.reached();
  save();
  await openOptions();
  fireEvent.click(toggleOf("Floating indicator"));
  await chip.answer();
  await settled();
  expect(stored().auto_paste).toBe(false);
  expect(stored().profiles[1].repositories).toEqual(["r1", "r2"]);
  expect(stored().show_overlay).toBe(true);
  expect(toggleOf("Floating indicator").checked).toBe(false);
  save();
  await settled();
  expect(stored().show_overlay).toBe(false);
});
it("keeps an unsaved model whether or not the setup card saves another one", async () => {
  render(<App />);
  await openProfiles();
  pick("small.en");
  for (const fails of [true, false]) {
    goTo("Dictation");
    const allow = refuse("save_settings");
    if (!fails) allow();
    pick("base.en");
    await settled();
    allow();
    expect(modelChoice().value).toBe(fails ? "tiny.en" : "base.en");
    await openProfiles();
    expect(modelChoice().value).toBe("small.en");
  }
  save();
  await settled();
  expect(stored().profiles[0].recognizer).toBe("small.en");
});
it("keeps a menu bar switch made after a switch in the window, while a chip is being saved", async () => {
  ready();
  twoProfiles();
  const reply = ipc.getMockImplementation()!;
  const choose = (id: string) =>
    (view.settings = { ...view.settings, active_profile: id });
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "choose_profile") choose(args?.id as string);
      return reply(name, args);
    },
  );
  render(<App />);
  // The write waits before it takes effect.
  let write = () => {};
  const before = ipc.getMockImplementation()!;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "save_settings" && savesOf().length === 1)
        await new Promise<void>((resolve) => (write = resolve));
      return before(name, args);
    },
  );
  fireEvent.click(await screen.findByRole("checkbox", { name: "homelab" }));
  await waitFor(() => expect(savesOf()).toHaveLength(1));
  fireEvent.change(screen.getByRole("combobox", { name: "Active profile" }), {
    target: { value: "default" },
  });
  expect(stored().active_profile).toBe("default");
  choose("code");
  choose("default");
  await act(async () => write());
  await settled();
  expect(stored().active_profile).toBe("default");
  expect(stored().profiles[1].repositories).toEqual(["r1", "r2"]);
});
it("tries a save again only a few times while the settings keep changing", async () => {
  render(<App />);
  await turnOffPaste();
  const reply = ipc.getMockImplementation()!;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "save_settings")
        throw "The settings changed during the save. Save again.";
      return reply(name, args);
    },
  );
  save();
  expect(await screen.findByText(/The settings changed during/)).toBeTruthy();
  await settled();
  expect(savesOf()).toHaveLength(4);
  expect(toggleOf("Automatic paste").checked).toBe(false);
  expect(saveButton().disabled).toBe(false);
});
it("shows a recording that the shortcut started while a chip is being saved", async () => {
  ready();
  twoProfiles();
  render(<App />);
  const chip = hold("save_settings");
  fireEvent.click(await screen.findByRole("checkbox", { name: "homelab" }));
  await chip.reached();
  view.phase = "recording";
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  expect(
    await screen.findByRole("button", { name: "Finish recording" }),
  ).toBeTruthy();
  await chip.answer();
});
it("shows no Settings saved beside the error of another chip", async () => {
  ready();
  twoProfiles();
  render(<App />);
  await screen.findByRole("checkbox", { name: "homelab" });
  const allow = refuse("save_settings");
  fireEvent.click(toggleOf("homelab"));
  await screen.findByText(/Cannot save settings/);
  const second = hold("save_settings");
  allow();
  fireEvent.click(toggleOf("homelab"));
  await second.reached();
  refuse("save_settings");
  fireEvent.click(toggleOf("conch"));
  await second.answer();
  expect(await screen.findByText(/Cannot save settings/)).toBeTruthy();
  expect(screen.queryByText("Settings saved")).toBeNull();
  expect(stored().profiles[1].repositories).toEqual(["r1", "r2"]);
  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  expect(screen.queryByText(/Cannot save settings/)).toBeNull();
  expect(screen.queryByText("Settings saved")).toBeNull();
});
it("ignores the failure of a view asked for before a later one that answered", async () => {
  render(<App />);
  await turnOffPaste();
  const reply = ipc.getMockImplementation()!;
  let fail = () => {};
  let first = true;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "view" && first) {
        first = false;
        await new Promise<void>((_, reject) => {
          fail = () => reject("The database is busy");
        });
      }
      return reply(name, args);
    },
  );
  act(() => void document.dispatchEvent(new Event("visibilitychange")));
  save();
  await screen.findByText("Settings saved");
  await settled();
  await act(async () => fail());
  expect(screen.queryByText(/The database is busy/)).toBeNull();
});
it("sends the whole suggestion, because the list can be older than the result", async () => {
  ready();
  const result = suggestionResult(false);
  view.result = {
    ...result,
    suggestions: [
      ...result.suggestions,
      { ...result.suggestions[0], start: 20, original: "min group" },
    ],
  };
  render(<App />);
  const second = async (name: string) =>
    fireEvent.click((await screen.findAllByRole("button", { name }))[1]);
  await second("Accept");
  await second("Accept and always replace");
  await second("Keep original");
  const suggestion = view.result.suggestions[1];
  const chosen = { suggestion, candidate: 0 };
  expect(ipc).toHaveBeenCalledWith("accept", chosen);
  expect(ipc).toHaveBeenCalledWith("accept_always", chosen);
  expect(ipc).toHaveBeenCalledWith("reject", { suggestion });
});
it("keeps the mappings of a removed repository and lets them move to another scope", async () => {
  twoProfiles();
  const mapping = {
    phrase: "use effect",
    replacement: "useEffect",
    repository: "r1" as string | null,
    enabled: true,
  };
  (view.settings.mappings as unknown[]).push(mapping);
  render(<App />);
  await openRepositories();
  fireEvent.click(screen.getByRole("button", { name: "Remove conch" }));
  save();
  await settled();
  expect(stored().repositories.map((r) => r.id)).toEqual(["r2"]);
  expect(stored().mappings).toEqual([mapping]);
  await openMappings();
  const scope = screen.getByRole("combobox", {
    name: "Scope",
  }) as HTMLSelectElement;
  expect(scope.selectedOptions[0].textContent).toBe("Removed repository");
  fireEvent.change(scope, { target: { value: "" } });
  save();
  await settled();
  expect(stored().mappings).toEqual([{ ...mapping, repository: null }]);
});

it("writes the settings for one chip at a time, so many in a row all count", async () => {
  ready();
  twoProfiles();
  view.settings.profiles[1].repositories = [];
  const names = Array.from({ length: 8 }, (_, i) => `repo${i}`);
  view.settings.repositories = names.map((name) => ({
    id: name,
    root: `/work/${name}`,
    exclusions: [],
  }));
  render(<App />);
  await screen.findByRole("checkbox", { name: "repo0" });
  for (const name of names) fireEvent.click(toggleOf(name));
  await settled();
  await waitFor(() => expect(stored().profiles[1].repositories).toEqual(names));
  expect(savesOf()).toHaveLength(names.length);
});
it("does not bring back a mapping that was learned and deleted while a chip is being saved", async () => {
  ready();
  twoProfiles();
  view.result = suggestionResult(false);
  const reply = ipc.getMockImplementation()!;
  ipc.mockImplementation(
    async (name: string, args?: Record<string, unknown>) => {
      if (name === "accept_always")
        view.settings = {
          ...view.settings,
          mappings: [
            { phrase: "max group", replacement: "maxGroups", repository: null },
          ] as never,
        };
      return reply(name, args);
    },
  );
  render(<App />);
  const chip = hold("save_settings");
  fireEvent.click(await screen.findByRole("checkbox", { name: "homelab" }));
  await chip.reached();
  await go("Accept and always replace");
  await settled();
  await openMappings();
  await go("Remove mapping");
  await chip.answer();
  await settled();
  expect(screen.queryByLabelText("Spoken phrase")).toBeNull();
  expect(saveButton().disabled).toBe(false);
});
it("keeps a choice made back to the saved value while the draft is being saved after another one", async () => {
  render(<App />);
  await turnOffPaste();
  goTo("Dictation");
  const first = hold("save_settings");
  await screen.findByRole("combobox", { name: "Recognition model" });
  pick("base.en");
  await first.reached();
  save();
  const second = hold("save_settings");
  await first.answer();
  await second.reached();
  await openProfiles();
  expect(modelChoice().value).toBe("tiny.en");
  await second.answer();
  await settled();
  expect(stored().profiles[0].recognizer).toBe("base.en");
  expect(stored().auto_paste).toBe(false);
  expect(modelChoice().value).toBe("base.en");
  expect(screen.queryByRole("button", { name: "Save changes" })).toBeNull();
});
it("says that a chip had no effect when its profile was just deleted", async () => {
  ready();
  twoProfiles();
  render(<App />);
  await openProfiles();
  await go("Delete profile");
  goTo("Dictation");
  await screen.findByRole("checkbox", { name: "homelab" });
  const first = hold("save_settings");
  save();
  await first.reached();
  fireEvent.click(toggleOf("homelab"));
  await first.answer();
  expect(await screen.findByText(/That profile no longer exists/)).toBeTruthy();
  expect(savesOf()).toHaveLength(1);
});
it("says that a chip had no effect when its repository was just removed", async () => {
  ready();
  twoProfiles();
  render(<App />);
  await go("Vocabulary", "Repositories");
  fireEvent.click(
    await screen.findByRole("button", { name: /^Remove .*homelab$/ }),
  );
  goTo("Dictation");
  await screen.findByRole("checkbox", { name: "homelab" });
  const first = hold("save_settings");
  save();
  await first.reached();
  fireEvent.click(toggleOf("homelab"));
  await first.answer();
  expect(
    await screen.findByText(/That repository no longer exists/),
  ).toBeTruthy();
  expect(savesOf()).toHaveLength(1);
});
it("does not bring back a model saved before the latest one when the refresh between them fails", async () => {
  render(<App />);
  await turnOffPaste();
  await openProfiles();
  pick("base.en");
  goTo("Dictation");
  const allow = refuse("view");
  pick("base.en");
  await waitFor(() => expect(savesOf()).toHaveLength(1));
  await settled();
  expect(modelChoice().value).toBe("base.en");
  pick("small.en");
  await waitFor(() => expect(savesOf()).toHaveLength(2));
  allow();
  await settled();
  save();
  await settled();
  expect(stored().auto_paste).toBe(false);
  expect(stored().profiles[0].recognizer).toBe("small.en");
});

it("does not promise an automatic paste before the first result when it is off", async () => {
  ready();
  view.settings.auto_paste = false;
  render(<App />);
  await screen.findByLabelText("Editable result");
  expect(screen.queryByText(/receive one paste/)).toBeNull();
  expect(
    screen.getByRole("button", { name: "Timing and details in Logs" }),
  ).toBeTruthy();
});
it("groups dictation options by recording and delivery", async () => {
  render(<App />);
  await openOptions();
  const recording = within(screen.getByRole("group", { name: "Recording" }));
  expect(recording.getByLabelText("Activation")).toBeTruthy();
  expect(recording.getByLabelText("Floating indicator")).toBeTruthy();
  const delivery = within(screen.getByRole("group", { name: "Delivery" }));
  expect(delivery.getByLabelText("Automatic paste")).toBeTruthy();
});
it("distinguishes microphone selection from microphone permission", async () => {
  ready();
  render(<App />);
  await openSettings();
  expect(screen.getByRole("heading", { name: "Audio input" })).toBeTruthy();
  expect(screen.getByText("Microphone access")).toBeTruthy();
  expect(screen.getByRole("combobox", { name: "Microphone" })).toBeTruthy();
});
it("keeps hesitation tokens language-specific and excluded terms global", async () => {
  render(<App />);
  await go("Vocabulary");
  await go("Cleanup words");
  const perLanguage = within(
    screen.getByRole("group", { name: "Basic cleanup" }),
  );
  expect(perLanguage.getByLabelText("Language")).toBeTruthy();
  expect(perLanguage.getByLabelText("Hesitation tokens")).toBeTruthy();
  const all = within(screen.getByRole("group", { name: "All languages" }));
  expect(all.getByLabelText("Excluded literal terms")).toBeTruthy();
});
it("names an empty profile at the invalid field", async () => {
  render(<App />);
  await openProfiles();
  const name = screen.getByLabelText("Profile name");
  fireEvent.change(name, { target: { value: " " } });
  expect(name.getAttribute("aria-invalid")).toBe("true");
  expect(
    document.getElementById(name.getAttribute("aria-describedby")!)
      ?.textContent,
  ).toMatch(/Give the profile a name/);
  expect(screen.getByRole("button", { name: /Unnamed profile/ })).toBeTruthy();
});
it("keeps the model and privacy note in the recorder while setting up a single profile", async () => {
  render(<App />);
  const recorder = within(
    await screen.findByRole("region", { name: "Recorder" }),
  );
  expect(
    recorder.getByText("Tiny (English), Basic only, No repositories"),
  ).toBeTruthy();
  expect(
    recorder.getByText("Speech and cleanup stay on this device."),
  ).toBeTruthy();
  expect(screen.getByRole("region", { name: "Dictation setup" })).toBeTruthy();
});
it("shows paste permission without claiming paste is on when delivery is clipboard only", async () => {
  ready();
  view.settings.auto_paste = false;
  render(<App />);
  await openSettings();
  expect(
    screen.getByText("Accessibility allowed. Automatic paste is off."),
  ).toBeTruthy();
  expect(screen.queryByText(/automatic paste is enabled/i)).toBeNull();
});

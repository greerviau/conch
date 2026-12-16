import { useState } from "react";
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  act,
  cleanup,
  fireEvent,
  render,
  screen,
  waitFor,
  within,
} from "@testing-library/react";
import { ComputerUsePage } from "./ComputerUse";
import type { Choices, ComputerUse, Needs, View } from "./types";

const ipc = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc }));
const heard = vi.hoisted(
  () => new Map<string, (event: { payload: unknown }) => void>(),
);
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(
    async (name: string, callback: (event: { payload: unknown }) => void) => {
      heard.set(name, callback);
      return () => heard.delete(name);
    },
  ),
}));
const all: Needs = {
  driver: true,
  accessibility: true,
  screen: true,
  assistant: true,
  problem: "",
};
const offered: Choices = {
  codex_models: [
    { id: "gpt-6.2-sol", label: "GPT-6.2 Sol" },
    { id: "gpt-6.3-astra", label: "GPT-6.3 Astra" },
  ],
  voices: [
    { id: "F1", label: "Woman 1" },
    { id: "M1", label: "Man 1" },
    { id: "system", label: "macOS voice" },
  ],
  speech: false,
  speech_size: 401_000_000,
};
const saved: ComputerUse = {
  enabled: false,
  shortcut: "CommandOrControl+Shift+KeyK",
  assistant: "claude",
  model: "claude-opus-5-5",
  codex_model: "gpt-6.2-sol",
  hermes: "http://127.0.0.1:8642",
  context: "",
  keep_open: false,
  wake: false,
  wake_words: ["Hey Jarvis"],
  wake_models: [],
  sensitivity: "balanced",
  judge: false,
  early: "prepare",
  point: true,
  speak: false,
  voice: "F1",
  quality: "balanced",
  access: "sensitive",
  apps: [],
};
let needs = all;
let choices = offered;
/** What the backend answers, apart from the needs. */
const other = (name: string) =>
  name === "computer_choices" ? Promise.resolve(choices) : undefined;
const asked = () =>
  ipc.mock.calls.filter(([name]) => name === "computer_needs");
const command =
  vi.fn<(name: string, args?: Record<string, unknown>) => Promise<boolean>>();
const changed = vi.fn();
beforeEach(() => {
  needs = all;
  choices = offered;
  command.mockReset().mockResolvedValue(true);
  changed.mockReset();
  ipc.mockReset();
  ipc.mockImplementation(
    (name: string) => other(name) ?? Promise.resolve(needs),
  );
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});
function Page({ stored }: { stored: ComputerUse }) {
  const [draft, setDraft] = useState(stored);
  const [kept, setKept] = useState(stored);
  const view = {
    settings: { computer_use: kept },
    claude_models: [
      { id: "claude-sonnet-5-5", label: "Claude Sonnet 5.5" },
      { id: "claude-opus-5-5", label: "Claude Opus 5.5" },
    ],
  } as unknown as View;
  return (
    <>
      <ComputerUsePage
        view={view}
        draft={draft}
        onChange={(patch) => {
          changed(patch);
          setDraft((d) => ({ ...d, ...patch }));
        }}
        command={command}
        onCapture={async () => {}}
      />
      <button onClick={() => setKept(draft)}>Save</button>
    </>
  );
}
const open = async (stored: Partial<ComputerUse> = {}) => {
  render(<Page stored={{ ...saved, ...stored }} />);
  // The first check starts with the next turn of the timers.
  await act(async () => {
    if (vi.isFakeTimers()) await vi.advanceTimersByTimeAsync(0);
    else await new Promise((resolve) => setTimeout(resolve, 1));
  });
};
const button = (name: string) =>
  screen.getByRole("button", { name }) as HTMLButtonElement;
const toggle = () =>
  screen.getByRole("checkbox", { name: "Computer use" }) as HTMLInputElement;

it("offers each missing part in turn and cannot turn on before all are there", async () => {
  needs = {
    driver: false,
    accessibility: false,
    screen: false,
    assistant: false,
    problem: "Install Claude Code first",
  };
  await open();
  expect(toggle().disabled).toBe(true);
  expect(button("Turn on computer use").disabled).toBe(true);
  expect(button("Allow Accessibility").disabled).toBe(true);
  expect(screen.getByText("Install Claude Code first")).toBeTruthy();

  let finish: (done: boolean) => void = () => {};
  command.mockImplementation(
    () => new Promise<boolean>((resolve) => (finish = resolve)),
  );
  fireEvent.click(button("Download, 73 MB"));
  expect(command).toHaveBeenCalledWith("computer_driver");
  act(() => heard.get("driver-progress")!({ payload: [36, 72] }));
  expect(screen.getByText("Downloading, 50%")).toBeTruthy();
  expect(button("Download, 73 MB").disabled).toBe(true);
  needs = { ...needs, driver: true };
  await act(async () => finish(true));
  expect(screen.queryByRole("button", { name: "Download, 73 MB" })).toBeNull();
  fireEvent.click(button("Allow Screen Recording"));
  expect(command).toHaveBeenLastCalledWith("computer_grant");
});
it("notices a permission that is allowed in System Settings", async () => {
  vi.useFakeTimers();
  needs = { ...all, screen: false };
  await open();
  expect(button("Allow Screen Recording")).toBeTruthy();
  needs = all;
  await act(() => vi.advanceTimersByTimeAsync(3000));
  expect(
    screen.queryByRole("button", { name: "Allow Screen Recording" }),
  ).toBeNull();
  expect(button("Turn on computer use").disabled).toBe(false);
  const before = asked().length;
  await act(() => vi.advanceTimersByTimeAsync(30_000));
  expect(asked()).toHaveLength(before);
});
it("asks once at a time and offers another check when one fails", async () => {
  vi.useFakeTimers();
  needs = { ...all, screen: false };
  await open();
  let fail = () => {};
  ipc.mockImplementation(
    (name: string) =>
      other(name) ??
      new Promise((_, reject) => (fail = () => reject("no answer"))),
  );
  ipc.mockClear();
  await act(() => vi.advanceTimersByTimeAsync(12_000));
  cleanup();
  await open();
  expect(asked()).toHaveLength(1);
  await act(async () => fail());
  expect(screen.getByRole("alert").textContent).toContain("could not check");
  ipc.mockImplementation((name: string) => other(name) ?? Promise.resolve(all));
  const again = within(screen.getByRole("alert")).getByRole("button");
  await act(async () => fireEvent.click(again));
  expect(screen.queryByRole("alert")).toBeNull();
  expect(button("Turn on computer use").disabled).toBe(false);
});
it("turns on and off, and opens the widget only while it is on", async () => {
  await open();
  expect(screen.queryByRole("button", { name: "Open widget" })).toBeNull();
  fireEvent.click(button("Turn on computer use"));
  await waitFor(() =>
    expect(command).toHaveBeenCalledWith("computer_enable", { enabled: true }),
  );
  cleanup();
  // It can be turned off when a part is gone.
  needs = { ...all, driver: false };
  await open({ enabled: true });
  fireEvent.click(button("Open widget"));
  expect(command).toHaveBeenLastCalledWith("computer_open");
  fireEvent.click(toggle());
  await waitFor(() =>
    expect(command).toHaveBeenLastCalledWith("computer_enable", {
      enabled: false,
    }),
  );
});
it("records another shortcut for the widget", async () => {
  await open();
  fireEvent.click(button("Controls"));
  expect(screen.getByText("Command + Shift + K")).toBeTruthy();
  fireEvent.click(button("Change shortcut"));
  const capture = await screen.findByRole("button", {
    name: "Press your shortcut",
  });
  fireEvent.keyDown(capture, { key: "F6", code: "F6" });
  fireEvent.keyUp(capture, { key: "F6", code: "F6" });
  await waitFor(() =>
    expect(command).toHaveBeenCalledWith("computer_shortcut", {
      shortcut: "F6",
    }),
  );
});
it("restricts an app, and offers no rule looser than the default", async () => {
  await open({ access: "every" });
  fireEvent.click(button("Permissions"));
  const name = screen.getByLabelText("App name");
  fireEvent.change(name, { target: { value: " Messages " } });
  fireEvent.click(button("Restrict app"));
  expect(changed).toHaveBeenLastCalledWith({
    apps: [{ name: "Messages", access: "blocked" }],
  });
  fireEvent.change(name, { target: { value: "messages" } });
  expect(button("Restrict app").disabled).toBe(true);
  const rule = screen.getByLabelText("Messages access") as HTMLSelectElement;
  const offered = within(rule)
    .getAllByRole("option")
    .map((option) => option.textContent);
  expect(offered).toEqual(["Every action", "Blocked"]);
  fireEvent.change(rule, { target: { value: "every" } });
  expect(changed).toHaveBeenLastCalledWith({
    apps: [{ name: "Messages", access: "every" }],
  });
  fireEvent.click(button("Remove the rule for Messages"));
  expect(changed).toHaveBeenLastCalledWith({ apps: [] });
  fireEvent.change(screen.getByLabelText("Default app access"), {
    target: { value: "blocked" },
  });
  expect(changed).toHaveBeenLastCalledWith({ access: "blocked" });
});
it("previews the widget without any effect", async () => {
  await open();
  const preview = screen.getByRole("region", { name: "Widget preview" });
  fireEvent.click(within(preview).getByRole("button", { name: "Asking" }));
  const sample = within(preview).getByText("Press Send?");
  // No key or pointer reaches the sample.
  expect(sample.closest("[inert]")).toBeTruthy();
  fireEvent.click(within(preview).getByText("Allow once"));
  const reads = ["computer_needs", "computer_choices"];
  expect(ipc.mock.calls.every(([name]) => reads.includes(name))).toBe(true);
  expect(command).not.toHaveBeenCalled();
});

const choose = (label: string, value: string) =>
  fireEvent.change(screen.getByLabelText(label), { target: { value } });
it("checks the assistant that is chosen and turns on only after a save", async () => {
  await open();
  expect(button("Turn on computer use").disabled).toBe(false);
  needs = { ...all, assistant: false, problem: "Set HERMES_API_KEY first" };
  choose("Assistant", "hermes");
  expect(changed).toHaveBeenLastCalledWith({ assistant: "hermes" });
  expect(await screen.findByText("Set HERMES_API_KEY first")).toBeTruthy();
  expect(asked().at(-1)![1]).toEqual({
    assistant: "hermes",
    hermes: saved.hermes,
  });
  expect(screen.queryByLabelText("Computer use model")).toBeNull();
  expect(screen.getByText(/your Hermes server/)).toBeTruthy();
  needs = all;
  choose("Hermes address", "http://10.0.0.5:8642");
  await waitFor(() =>
    expect(asked().at(-1)![1]).toEqual({
      assistant: "hermes",
      hermes: "http://10.0.0.5:8642",
    }),
  );
  expect(button("Turn on computer use").disabled).toBe(true);
  expect(screen.getByText(/Save your changes before/)).toBeTruthy();
  // Conch checks the address only once it is saved, so a save asks again.
  const before = asked().length;
  fireEvent.click(button("Save"));
  await waitFor(() => expect(asked()).toHaveLength(before + 1));
  await waitFor(() =>
    expect(button("Turn on computer use").disabled).toBe(false),
  );
});
it("keeps a text about the user for the assistant", async () => {
  await open({ context: "I use Gmail." });
  const text = screen.getByLabelText("Your context") as HTMLTextAreaElement;
  expect(text.value).toBe("I use Gmail.");
  choose("Your context", "I use Gmail in Brave.");
  expect(changed).toHaveBeenLastCalledWith({
    context: "I use Gmail in Brave.",
  });
});
it("ignores the answer about an assistant that is no longer chosen", async () => {
  await open();
  const answers: ((needs: Needs) => void)[] = [];
  ipc.mockImplementation(
    (name: string) =>
      other(name) ?? new Promise((resolve) => answers.push(resolve)),
  );
  choose("Assistant", "codex");
  await waitFor(() => expect(answers).toHaveLength(1));
  choose("Assistant", "hermes");
  await waitFor(() => expect(answers).toHaveLength(2));
  await act(async () => answers[1](all));
  await act(async () =>
    answers[0]({ ...all, assistant: false, problem: "Install Codex first" }),
  );
  expect(screen.queryByText("Install Codex first")).toBeNull();
});
it("offers the models of Codex", async () => {
  await open({ assistant: "codex" });
  choose("Computer use model", "gpt-6.3-astra");
  expect(changed).toHaveBeenLastCalledWith({ codex_model: "gpt-6.3-astra" });
});
it("offers the wake words before they are on, and keeps at least one", async () => {
  await open();
  fireEvent.click(button("Controls"));
  expect(button("Remove Hey Jarvis").disabled).toBe(true);
  const entry = screen.getByLabelText("Wake word");
  for (const [text, refused] of [
    ["  hey   jarvis ", true],
    ["...", true],
    [" Hey  Conch ", false],
  ] as const) {
    fireEvent.change(entry, { target: { value: text } });
    expect(button("Add wake word").disabled).toBe(refused);
  }
  fireEvent.click(button("Add wake word"));
  expect(changed).toHaveBeenLastCalledWith({
    wake_words: ["Hey Jarvis", "Hey Conch"],
  });
  fireEvent.click(button("Remove Hey Jarvis"));
  expect(changed).toHaveBeenLastCalledWith({ wake_words: ["Hey Conch"] });
  choose("Sensitivity", "high");
  expect(changed).toHaveBeenLastCalledWith({ sensitivity: "high" });
});
it("adds a wake word file, which can replace the phrases", async () => {
  await open();
  fireEvent.click(button("Controls"));
  const model = { file: "1.onnx", name: "Hey Conch" };
  const answers: (() => Promise<unknown>)[] = [
    () => Promise.resolve(null),
    () => Promise.reject("This is no openWakeWord file"),
    () => Promise.resolve(model),
  ];
  ipc.mockImplementation((name: string) =>
    name === "computer_wake_model" ? answers.shift()!() : Promise.resolve(all),
  );
  const add = () =>
    act(async () => void fireEvent.click(button("Add .onnx file")));
  // The user closed the file window.
  await add();
  expect(changed).not.toHaveBeenCalled();
  await add();
  expect(screen.getByRole("alert").textContent).toContain("no openWakeWord");
  await add();
  expect(screen.queryByRole("alert")).toBeNull();
  expect(changed).toHaveBeenLastCalledWith({ wake_models: [model] });
  fireEvent.click(button("Remove Hey Jarvis"));
  expect(changed).toHaveBeenLastCalledWith({ wake_words: [] });
  expect(button("Remove the file Hey Conch").disabled).toBe(true);
});
it("turns each way to listen and to answer on and off", async () => {
  await open();
  fireEvent.click(button("Controls"));
  for (const [name, patch] of [
    ["Keep mic open", { keep_open: true }],
    ["Listen for a wake word", { wake: true }],
    ["Point at things", { point: false }],
    ["Speak answers", { speak: true }],
  ] as const) {
    fireEvent.click(screen.getByRole("checkbox", { name }));
    expect(changed).toHaveBeenLastCalledWith(patch);
  }
  expect(screen.getByText(/opens an app you name/)).toBeTruthy();
  choose("While you speak", "act");
  expect(changed).toHaveBeenLastCalledWith({ early: "act" });
  expect(screen.getByText(/gets your words as you say them/)).toBeTruthy();
});
it("says that Hermes gets only whole requests", async () => {
  await open({ ...saved, assistant: "hermes", early: "act" });
  fireEvent.click(button("Controls"));
  expect(screen.getByText(/^Hermes gets only whole requests/)).toBeTruthy();
});
it("asks whether Jev works only once it is on, and says why it does not", async () => {
  ipc.mockImplementation((name: string) =>
    name === "computer_judge"
      ? Promise.resolve("Set JEV_API_KEY in your shell profile")
      : (other(name) ?? Promise.resolve(needs)),
  );
  await open();
  fireEvent.click(button("Controls"));
  const tried = () =>
    ipc.mock.calls.filter(([name]) => name === "computer_judge");
  expect(tried()).toHaveLength(0);
  const jev = screen.getByRole("checkbox", { name: "Judge speech with Jev" });
  fireEvent.click(jev);
  expect(changed).toHaveBeenLastCalledWith({ judge: true });
  expect((await screen.findByRole("alert")).textContent).toContain(
    "Set JEV_API_KEY",
  );
  fireEvent.click(jev);
  expect(screen.queryByRole("alert")).toBeNull();
  expect(tried()).toHaveLength(1);
});
it("downloads the voice, plays it as drafted, and needs neither for macOS", async () => {
  await open({ speak: true });
  fireEvent.click(button("Controls"));
  expect(screen.getByText(/speaks with the macOS voice/)).toBeTruthy();
  let finish: (done: boolean) => void = () => {};
  command.mockImplementation(
    () => new Promise<boolean>((resolve) => (finish = resolve)),
  );
  fireEvent.click(button("Download, 401 MB"));
  act(() => heard.get("speech-progress")!({ payload: [99, 200] }));
  expect(screen.getByText("Downloading, 49%")).toBeTruthy();
  choices = { ...offered, speech: true };
  await act(async () => finish(true));
  expect(screen.queryByText(/speaks with the macOS voice/)).toBeNull();
  expect(screen.getByText("Installed")).toBeTruthy();
  choose("Voice", "M1");
  choose("Voice quality", "best");
  fireEvent.click(button("Play"));
  expect(command).toHaveBeenLastCalledWith("computer_sample", {
    voice: "M1",
    quality: "best",
  });
  choose("Voice", "system");
  expect(screen.queryByLabelText("Voice quality")).toBeNull();
});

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
  sound: "allowed",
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
  apps: ["Mail", "T3 Code (Beta)"],
};
const saved: ComputerUse = {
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
  wake_models: [],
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
  size: "small",
  tuck: true,
  linger: 30,
  approval: "click",
  quick: true,
  access: "sensitive",
  careful: "every",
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
    sound: "unasked",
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
it("turns on without access to the sound of the Mac, and notices when it comes", async () => {
  vi.useFakeTimers();
  needs = { ...all, sound: "unasked" };
  await open();
  expect(button("Turn on computer use").disabled).toBe(false);
  const before = asked().length;
  await act(() => vi.advanceTimersByTimeAsync(30_000));
  expect(asked()).toHaveLength(before);
  await act(async () => fireEvent.click(button("Allow System audio")));
  expect(command).toHaveBeenLastCalledWith("computer_sound");
  needs = all;
  await act(() => vi.advanceTimersByTimeAsync(3000));
  expect(screen.queryByRole("button", { name: /System audio/ })).toBeNull();
});
it("says beside what keeps the microphone on that it also hears the Mac", async () => {
  vi.useFakeTimers();
  const said = () => screen.queryByText(/also hears what your Mac plays/);
  needs = { ...all, sound: "denied" };
  await open({ keep_open: false, wake: false });
  fireEvent.click(button("Controls"));
  expect(said()).toBeNull();
  for (const name of ["Keep mic open", "Listen for a wake word"]) {
    const box = screen.getByRole("checkbox", { name });
    fireEvent.click(box);
    expect(said(), name).toBeTruthy();
    fireEvent.click(box);
    expect(said(), name).toBeNull();
  }
  fireEvent.click(screen.getByRole("checkbox", { name: "Keep mic open" }));
  await act(async () => fireEvent.click(button("Allow System audio")));
  expect(command).toHaveBeenLastCalledWith("computer_sound");
  needs = all;
  await act(() => vi.advanceTimersByTimeAsync(3000));
  expect(said()).toBeNull();
});
it("says nothing of the sound on a Mac that cannot share it", async () => {
  needs = { ...all, sound: "unknown" };
  await open();
  expect(screen.queryByText("System audio")).toBeNull();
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
it("gives one app a rule of its own, looser or stricter than the others", async () => {
  await open();
  fireEvent.click(button("Permissions"));
  const name = screen.getByLabelText("App name") as HTMLInputElement;
  const offers = [...name.list!.options].map((option) => option.value);
  expect(offers).toEqual(["Mail", "T3 Code (Beta)"]);
  fireEvent.change(name, { target: { value: " Messages " } });
  fireEvent.click(button("Add app"));
  expect(changed).toHaveBeenLastCalledWith({
    apps: [{ name: "Messages", access: "every" }],
  });
  fireEvent.change(name, { target: { value: "messages" } });
  expect(button("Add app").disabled).toBe(true);
  const options = (label: string) =>
    within(screen.getByLabelText(label))
      .getAllByRole("option")
      .map((option) => option.textContent);
  expect(options("Messages access")).toEqual([
    "Nothing",
    "Sending, deleting, paying",
    "Every action",
    "Blocked",
  ]);
  expect(screen.queryByText(/without asking/)).toBeNull();
  choose("Messages access", "free");
  expect(changed).toHaveBeenLastCalledWith({
    apps: [{ name: "Messages", access: "free" }],
  });
  expect(screen.getByText(/without asking/)).toBeTruthy();
  fireEvent.click(button("Remove the rule for Messages"));
  expect(changed).toHaveBeenLastCalledWith({ apps: [] });
  // Never asking is a choice for one app at a time.
  for (const label of ["Default app access", "Terminal and editor access"]) {
    expect(options(label)).not.toContain("Nothing");
  }
  choose("Default app access", "blocked");
  expect(changed).toHaveBeenLastCalledWith({ access: "blocked" });
  choose("Terminal and editor access", "sensitive");
  expect(changed).toHaveBeenLastCalledWith({ careful: "sensitive" });
});
it("lets a spoken yes count only when the user chooses that", async () => {
  await open();
  fireEvent.click(button("Permissions"));
  const approval = screen.getByLabelText("Approve with") as HTMLSelectElement;
  expect(approval.value).toBe("click");
  expect(
    within(approval)
      .getAllByRole("option")
      .map((option) => option.textContent),
  ).toEqual(["Click only", 'Click or "yes, approve it"', 'Click or "yes"']);
  expect(screen.queryByText(/Anyone it hears/)).toBeNull();
  choose("Approve with", "phrase");
  expect(changed).toHaveBeenLastCalledWith({ approval: "phrase" });
  expect(screen.getByText(/Anyone it hears/)).toBeTruthy();
  choose("Approve with", "yes");
  expect(changed).toHaveBeenLastCalledWith({ approval: "yes" });
  expect(screen.getByText("Password managers and Conch")).toBeTruthy();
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
  expect(screen.getByText(/^Save your changes first/)).toBeTruthy();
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
it("adds and removes wake word files", async () => {
  await open({ wake_by: "file" });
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
  fireEvent.click(button("Remove Hey Conch"));
  expect(changed).toHaveBeenLastCalledWith({ wake_models: [] });
});
it("turns each way to listen and to answer on and off", async () => {
  await open();
  fireEvent.click(button("Controls"));
  for (const [name, patch] of [
    ["Keep mic open", { keep_open: true }],
    ["Listen for a wake word", { wake: true }],
    ["Speak answers", { speak: true }],
    ["Hide in full screen", { tuck: false }],
    ["Draw on the screen", { draw: false }],
    ["Quick actions", { quick: false }],
  ] as const) {
    fireEvent.click(screen.getByRole("checkbox", { name }));
    expect(changed).toHaveBeenLastCalledWith(patch);
  }
  expect(screen.getByText(/Opens the app you name/)).toBeTruthy();
  const answers = screen.getByRole("group", { name: "Show answers" });
  fireEvent.click(within(answers).getByText("In the widget"));
  expect(changed).toHaveBeenLastCalledWith({ answers: "widget" });
  // The widget has a size of its own.
  expect(screen.queryByRole("group", { name: "Answer size" })).toBeNull();
  choose("While you speak", "act");
  expect(changed).toHaveBeenLastCalledWith({ early: "act" });
  expect(screen.getByText(/as you talk/)).toBeTruthy();
});
it("lists what Conch remembers while that is on", async () => {
  const memories = ["You take the 9:10", "Robin is your boss"];
  await open({ ...saved, memories });
  fireEvent.click(button("Controls"));
  expect(screen.queryByText("You take the 9:10")).toBeNull();
  fireEvent.click(screen.getByRole("checkbox", { name: "Remember things" }));
  expect(changed).toHaveBeenLastCalledWith({ remember: true });
  cleanup();

  await open({ ...saved, memories, remember: true });
  fireEvent.click(button("Controls"));
  fireEvent.click(button("Remove You take the 9:10"));
  expect(changed).toHaveBeenLastCalledWith({
    memories: ["Robin is your boss"],
  });
  const add = button("Add") as HTMLButtonElement;
  const entry = screen.getByLabelText("Something to remember");
  fireEvent.change(entry, { target: { value: " robin is your  BOSS" } });
  expect(add.disabled).toBe(true);
  fireEvent.change(entry, { target: { value: " You drink  tea " } });
  fireEvent.click(add);
  expect(changed).toHaveBeenLastCalledWith({
    memories: ["Robin is your boss", "You drink tea"],
  });
});
it("says that Hermes gets only whole requests", async () => {
  await open({ ...saved, assistant: "hermes", early: "act" });
  fireEvent.click(button("Controls"));
  expect(screen.getByText(/^Hermes waits for the whole request/)).toBeTruthy();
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
  expect(screen.getByText(/macOS voice until/)).toBeTruthy();
  let finish: (done: boolean) => void = () => {};
  command.mockImplementation(
    () => new Promise<boolean>((resolve) => (finish = resolve)),
  );
  fireEvent.click(button("Download, 401 MB"));
  act(() => heard.get("speech-progress")!({ payload: [99, 200] }));
  expect(screen.getByText("Downloading, 49%")).toBeTruthy();
  choices = { ...offered, speech: true };
  await act(async () => finish(true));
  expect(screen.queryByText(/macOS voice until/)).toBeNull();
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
it("opens the widget at one of nine places", async () => {
  await open();
  fireEvent.click(button("Controls"));
  const places = within(screen.getByRole("radiogroup", { name: "Position" }));
  const names = places
    .getAllByRole("radio")
    .map((place) => place.getAttribute("aria-label"));
  expect(names).toEqual([
    "Top left",
    "Top center",
    "Top right",
    "Left center",
    "Center",
    "Right center",
    "Bottom left",
    "Bottom center",
    "Bottom right",
  ]);
  const place = (name: string) =>
    places.getByRole("radio", { name }) as HTMLInputElement;
  expect(place("Bottom right").checked).toBe(true);
  fireEvent.click(place("Top center"));
  expect(changed).toHaveBeenLastCalledWith({ position: "top" });
  expect(place("Bottom right").checked).toBe(false);
});
it("shows the widget small or full", async () => {
  await open();
  fireEvent.click(button("Controls"));
  const sizes = within(screen.getByRole("group", { name: "Size" }));
  const pressed = (name: string) =>
    sizes.getByRole("button", { name }).getAttribute("aria-pressed") === "true";
  expect([pressed("Small"), pressed("Full")]).toEqual([true, false]);
  fireEvent.click(button("Full"));
  expect(changed).toHaveBeenLastCalledWith({ size: "full" });
  expect([pressed("Small"), pressed("Full")]).toEqual([false, true]);
});
it("wakes with typed phrases or with files, and shows only the chosen kind", async () => {
  await open({ wake_models: [{ file: "1.onnx", name: "Hey Conch" }] });
  fireEvent.click(button("Controls"));
  const words = within(screen.getByRole("group", { name: "Wake words" }));
  const shown = () =>
    ["Hey Jarvis", "Add wake word", "Hey Conch", "Add .onnx file"].filter(
      (text) => words.queryByText(text),
    );
  expect(shown()).toEqual(["Hey Jarvis", "Add wake word"]);
  choose("Wake with", "file");
  expect(changed).toHaveBeenLastCalledWith({ wake_by: "file" });
  expect(shown()).toEqual(["Hey Conch", "Add .onnx file"]);
  expect(words.getByRole("combobox", { name: "Sensitivity" })).toBeTruthy();
  choose("Wake with", "phrase");
  expect(shown()).toEqual(["Hey Jarvis", "Add wake word"]);
});
it("says that a wake word file is missing while it should listen for one", async () => {
  await open({ wake: true, wake_by: "file" });
  fireEvent.click(button("Controls"));
  const missing = () => screen.queryByText("Add a file to use a wake word.");
  expect(missing()).toBeTruthy();
  choose("Wake with", "phrase");
  expect(missing()).toBeNull();
});
it("offers three sizes for the answers on the screen", async () => {
  await open();
  fireEvent.click(button("Controls"));
  const sizes = within(screen.getByRole("group", { name: "Answer size" }));
  const chosen = () => sizes.getByRole("button", { pressed: true }).textContent;
  expect(sizes.getAllByRole("button").map((it) => it.textContent)).toEqual([
    "Small",
    "Medium",
    "Large",
  ]);
  expect(chosen()).toBe("Small");
  fireEvent.click(sizes.getByText("Large"));
  expect(changed).toHaveBeenLastCalledWith({ answer_size: "large" });
  expect(chosen()).toBe("Large");
});
it("keeps an answer in the widget for a while or until the next one", async () => {
  await open();
  fireEvent.click(button("Controls"));
  choose("Clear answers", "300");
  expect(changed).toHaveBeenLastCalledWith({ linger: 300 });
  choose("Clear answers", "0");
  expect(changed).toHaveBeenLastCalledWith({ linger: 0 });
});

it("labels the assistant picker and keeps its data destination beside it", async () => {
  await open();
  const picker = screen.getByRole("combobox", { name: "Assistant" });
  const row = within(picker.closest(".row") as HTMLElement);
  expect(row.getByText("Assistant")).toBeTruthy();
  expect(row.getByText(/pictures to Anthropic/)).toBeTruthy();
  expect(screen.getByText("Ready")).toBeTruthy();
});
it("leaves no choice about password managers and Conch itself", async () => {
  await open();
  fireEvent.click(button("Permissions"));
  const title = screen.getByText("Password managers and Conch");
  const fixed = within(title.closest(".row") as HTMLElement);
  expect(fixed.getByText("Blocked")).toBeTruthy();
  expect(fixed.queryByRole("combobox")).toBeNull();
});
it("keeps the wake word editor in its own group while listening is off", async () => {
  await open();
  fireEvent.click(button("Controls"));
  const words = within(screen.getByRole("group", { name: "Wake words" }));
  expect(words.getByRole("textbox", { name: "Wake word" })).toBeTruthy();
  expect(words.getByRole("combobox", { name: "Sensitivity" })).toBeTruthy();
  expect(words.queryByRole("checkbox", { name: "Speak answers" })).toBeNull();
});

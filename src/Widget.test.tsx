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
import { EMPTY, SILENT, Widget } from "./Widget";
import type { Board, Sight } from "./types";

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
let board: Board = EMPTY;
let linger = 0;
let small = false;
beforeEach(() => {
  board = EMPTY;
  linger = 0;
  small = false;
  ipc.mockReset();
  ipc.mockImplementation(async (name: string) =>
    name === "computer_state"
      ? board
      : name === "computer_linger"
        ? linger
        : name === "computer_look"
          ? { small, shortcut: "CommandOrControl+Shift+KeyK" }
          : undefined,
  );
});
/** Which part of the small widget lies at a place, which jsdom cannot tell without a layout. */
document.elementFromPoint = (x) =>
  document.querySelector(
    x > 350 ? ".icon svg" : x > 320 ? ".control svg" : ".shell",
  );
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});
const working: Board = {
  ...EMPTY,
  state: "working",
  phase: "thinking",
  app: "Mail",
  steps: [
    { text: "Open Mail", state: "done" },
    { text: "Press Reply", state: "running" },
  ],
};
const asking: Board = {
  ...working,
  question: {
    number: 7,
    step: "Press Send",
    reason: "send",
    app: "Mail",
    window: "New Message",
    fields: ["To: robin@example.test", "Message body: First\nSecond"],
    partial: false,
  },
};
const tell = (next: Board) =>
  act(() => heard.get("computer-state")!({ payload: next }));
const see = (next: Partial<Sight>) =>
  act(() => heard.get("computer-voice")!({ payload: { ...SILENT, ...next } }));
const status = () => screen.getByRole("status").textContent;
/** How to begin, as the full widget says it. */
const hint = () => document.querySelector(".note")?.textContent;
const entry = () => screen.getByLabelText("Request") as HTMLInputElement;
const type = (value: string) =>
  fireEvent.change(entry(), { target: { value } });
const calls = (name: string) =>
  ipc.mock.calls.filter(([called]) => called === name).map(([, args]) => args);
const start = async (state: Board) => {
  board = state;
  render(<Widget />);
  await waitFor(() => expect(calls("computer_state")).toHaveLength(1));
  await act(async () => undefined);
};

it("sends a typed request and clears the entry", async () => {
  await start(EMPTY);
  expect(screen.getByRole("status").textContent).toBe("Ask Conch");
  type("  reply to Robin ");
  fireEvent.submit(entry().form!);
  expect(calls("computer_submit")).toEqual([{ request: "reply to Robin" }]);
  expect(entry().value).toBe("");
  type("   ");
  fireEvent.submit(entry().form!);
  expect(calls("computer_submit")).toHaveLength(1);
});
it("gives the request back with the reason when it is refused", async () => {
  await start(EMPTY);
  ipc.mockRejectedValue("Turn on computer use first");
  type("reply to Robin");
  fireEvent.submit(entry().form!);
  expect((await screen.findByRole("alert")).textContent).toBe(
    "Turn on computer use first",
  );
  expect(entry().value).toBe("reply to Robin");
});
it("shows the steps while it works and only the answer when it is done", async () => {
  await start(working);
  expect(screen.getByRole("status").textContent).toBe("Working in Mail");
  expect(screen.getByText("Press Reply")).toBeTruthy();
  tell({ ...working, state: "done", phase: null, reply: "Sent nothing." });
  expect(screen.getByRole("status").textContent).toBe("Done");
  expect(screen.getByText("Sent nothing.")).toBeTruthy();
  expect(screen.queryByText("Press Reply")).toBeNull();
});
it("pauses the request from the first typed character until the entry is empty", async () => {
  await start(working);
  type("n");
  type("no");
  type("");
  expect(calls("computer_drafting").map(({ yes }) => yes)).toEqual([
    false,
    true,
    true,
    false,
  ]);
  tell({ ...working, phase: "typing" });
  expect(screen.getByRole("status").textContent).toBe("Paused while you type");
  tell({ ...working, phase: "dictating" });
  expect(screen.getByRole("status").textContent).toBe(
    "Paused while you dictate",
  );
  tell({ ...working, phase: "speaking" });
  expect(status()).toBe("Paused while you speak");
});
it("asks with the whole text of the window and answers that question only", async () => {
  await start(asking);
  expect(screen.getByRole("status").textContent).toBe("Review in Mail");
  expect(screen.getByRole("heading", { name: "Press Send?" })).toBeTruthy();
  expect(screen.getByText("Mail / New Message")).toBeTruthy();
  expect(screen.getByText(/First\s+Second/).textContent).toBe(
    "Message body: First\nSecond",
  );
  fireEvent.click(screen.getByRole("button", { name: "Do not allow" }));
  fireEvent.click(screen.getByRole("button", { name: "Allow once" }));
  expect(calls("computer_answer")).toEqual([
    { question: 7, yes: false },
    { question: 7, yes: true },
  ]);
  tell(working);
  expect(screen.queryByRole("button", { name: "Allow once" })).toBeNull();
});
it("pauses again when a hidden widget with a draft comes back", async () => {
  await start(working);
  type("no, to");
  ipc.mockClear();
  fireEvent.focus(window);
  expect(calls("computer_drafting")).toEqual([{ yes: true }]);
});
it("allows only with its button, never with a key in the entry", async () => {
  await start(asking);
  expect(document.activeElement?.textContent).not.toBe("Allow once");
  for (const key of ["Enter", " ", "y"])
    for (const target of [entry(), document.body]) {
      fireEvent.keyDown(target, { key });
      fireEvent.keyUp(target, { key });
    }
  fireEvent.submit(entry().form!);
  expect(calls("computer_answer")).toEqual([]);
});
it("names no window for an action outside of one", async () => {
  await start({
    ...asking,
    question: { ...asking.question!, app: "", window: "", fields: [] },
  });
  expect(screen.getByRole("status").textContent).toBe("Review");
  expect(screen.queryByText(/New Message/)).toBeNull();
});
it("says when it could read only part of the window", async () => {
  await start(asking);
  expect(screen.queryByText(/only part of this window/)).toBeNull();
  tell({ ...asking, question: { ...asking.question!, partial: true } });
  expect(screen.getByText(/only part of this window/)).toBeTruthy();
});
it("stops with Escape or the button while it works, and otherwise leaves the field", async () => {
  await start(working);
  expect(screen.queryByRole("button", { name: "Hide widget" })).toBeNull();
  fireEvent.keyDown(window, { key: "Escape" });
  fireEvent.click(screen.getByRole("button", { name: "Stop" }));
  expect(calls("computer_stop")).toHaveLength(2);
  expect(calls("computer_hide")).toHaveLength(0);
  // Escape gives the keyboard back, whatever else it does.
  expect(calls("computer_release")).toHaveLength(1);
  tell({ ...working, state: "stopped" });
  expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
  act(() => entry().focus());
  fireEvent.keyDown(window, { key: "Escape" });
  expect(document.activeElement).toBe(document.body);
  expect(calls("computer_release")).toHaveLength(2);
  expect(calls("computer_hide")).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "Hide widget" }));
  expect(calls("computer_stop")).toHaveLength(2);
  expect(calls("computer_hide")).toHaveLength(1);
});
it("takes the keyboard only for a click in the field, and gives it back", async () => {
  await start({ ...EMPTY, state: "done", reply: "Tuesday at 3." });
  const given = () => calls("computer_release").length;
  expect(document.activeElement).toBe(document.body);
  act(() => entry().focus());
  fireEvent.click(entry(), { detail: 1 });
  expect(given()).toBe(0);
  fireEvent.click(screen.getByText("Tuesday at 3."), { detail: 1 });
  expect(given()).toBe(1);
  expect(document.activeElement).toBe(document.body);
  // Selected words can be copied.
  getSelection()!.selectAllChildren(screen.getByText("Tuesday at 3."));
  fireEvent.click(screen.getByText("Tuesday at 3."), { detail: 1 });
  expect(given()).toBe(1);
  getSelection()!.removeAllRanges();
  fireEvent.click(screen.getByRole("button", { name: "Speak" }), { detail: 1 });
  expect(given()).toBe(2);
  // Whoever presses a button with the keyboard goes on with it.
  fireEvent.click(screen.getByRole("button", { name: "Speak" }), { detail: 0 });
  expect(given()).toBe(2);
  act(() => entry().focus());
  type("reply to Robin");
  fireEvent.submit(entry().form!);
  expect(given()).toBe(3);
  expect(document.activeElement).toBe(document.body);
});
it("keeps a newer event when the first answer arrives after it", async () => {
  let answer: (board: Board) => void = () => {};
  ipc.mockImplementation((name: string) =>
    name === "computer_state"
      ? new Promise((resolve) => (answer = resolve))
      : Promise.resolve(),
  );
  render(<Widget />);
  tell(working);
  await act(async () => answer(EMPTY));
  expect(screen.getByRole("status").textContent).toBe("Working in Mail");
});
it("gives the window the height of the page once for each height", async () => {
  let height = 120;
  const measured = vi
    .spyOn(HTMLElement.prototype, "offsetHeight", "get")
    .mockImplementation(() => height);
  await start(EMPTY);
  type("a");
  height = 200;
  tell(working);
  expect(calls("computer_fit")).toEqual([
    { small: true, height: 120 },
    { small: false, height: 120 },
    { small: false, height: 200 },
  ]);
  measured.mockRestore();
});
it("shows the words while the user speaks, and why nothing came of them", async () => {
  await start(EMPTY);
  expect(hint()).toBe("Press ⇧⌘K to talk.");
  fireEvent.click(screen.getByRole("button", { name: "Speak" }));
  expect(calls("computer_listen")).toHaveLength(1);
  see({ state: "listening", words: "Open Mail and" });
  expect(status()).toBe("Listening");
  expect(screen.getByText("Open Mail and")).toBeTruthy();
  fireEvent.keyDown(window, { key: "Escape" });
  fireEvent.click(screen.getByRole("button", { name: "Stop" }));
  expect(calls("computer_stop")).toHaveLength(2);
  expect(calls("computer_hide")).toHaveLength(0);
  fireEvent.click(screen.getByRole("button", { name: "Hide widget" }));
  expect(calls("computer_hide")).toHaveLength(1);
  see({ notice: "Conch heard no words. Try again." });
  expect(status()).toBe("Ask Conch");
  expect(screen.getByText("Conch heard no words. Try again.")).toBeTruthy();
});
it("has one button, which is the microphone or stops what goes on", async () => {
  await start({ ...EMPTY, state: "done", reply: "Tuesday at 3." });
  const only = () => {
    const form = within(entry().form!);
    expect(form.getAllByRole("button")).toHaveLength(1);
    const button = form.getByRole("button");
    expect(button.textContent).toBe("");
    return button;
  };
  expect(only().getAttribute("aria-label")).toBe("Speak");
  see({ open: true, state: "live" });
  expect(screen.getByText("Tuesday at 3.")).toBeTruthy();
  expect(status()).toBe("Done");
  expect(only().getAttribute("aria-label")).toBe("Stop listening");
  fireEvent.click(only());
  expect(calls("computer_mic_off")).toHaveLength(1);
  // It ends everything at once. Escape leaves the microphone on.
  tell(working);
  expect(only().getAttribute("aria-label")).toBe("Stop");
  fireEvent.click(only());
  expect(calls("computer_stop")).toHaveLength(1);
  expect(calls("computer_mic_off")).toHaveLength(2);
  fireEvent.keyDown(window, { key: "Escape" });
  expect(calls("computer_stop")).toHaveLength(2);
  expect(calls("computer_mic_off")).toHaveLength(2);
  tell({ ...EMPTY, state: "done" });
});
it("turns a muted microphone on again with its button", async () => {
  await start(EMPTY);
  see({ open: true, state: "muted" });
  expect(hint()).toBe('Muted. Say "unmute" or press ⇧⌘K.');
  fireEvent.click(screen.getByRole("button", { name: "Unmute" }));
  expect(calls("computer_listen")).toHaveLength(1);
  expect(calls("computer_mic_off")).toHaveLength(0);
});
it("keeps its one button while the user types, and Enter sends", async () => {
  await start(working);
  const button = () =>
    within(entry().form!).getByRole("button").getAttribute("aria-label");
  type("no, to Robin");
  expect(button()).toBe("Stop");
  fireEvent.click(screen.getByRole("button", { name: "Stop" }));
  expect(calls("computer_stop")).toHaveLength(1);
  expect(calls("computer_mic_off")).toHaveLength(0);
  expect(entry().value).toBe("no, to Robin");
  tell(EMPTY);
  expect(button()).toBe("Speak");
  see({ open: true, state: "muted" });
  expect(button()).toBe("Unmute");
  see({ open: true, on: true, state: "live" });
  expect(button()).toBe("Stop listening");
  fireEvent.submit(entry().form!);
  expect(calls("computer_submit")).toEqual([{ request: "no, to Robin" }]);
});
it("turns its button into stop and back without losing the keyboard", async () => {
  await start(EMPTY);
  const button = screen.getByRole("button", { name: "Speak" });
  button.focus();
  see({ open: true, on: true, state: "live" });
  expect(screen.getByRole("button", { name: "Stop listening" })).toBe(button);
  expect(document.activeElement).toBe(button);
  see({});
  expect(screen.getByRole("button", { name: "Speak" })).toBe(button);
});
it("shows waves that follow the voice whenever the microphone is on", async () => {
  await start(EMPTY);
  const waves = () => screen.queryByRole("img", { name: "Microphone on" });
  const heights = () =>
    [...waves()!.querySelectorAll("span")].map((bar) => bar.style.height);
  const hear = (level: number) =>
    act(() => heard.get("computer-level")!({ payload: level }));
  expect(waves()).toBeNull();
  see({ open: true, on: true, state: "live" });
  const flat = ["5px", "5px", "5px", "5px", "5px"];
  expect(heights()).toEqual(flat);
  hear(1);
  expect(heights()).toEqual(["14px", "20.3px", "23px", "17.6px", "13.1px"]);
  hear(0);
  expect(heights()).toEqual(flat);
  // Also while the user types, and while a task runs.
  type("reply to Robin");
  expect(waves()).toBeTruthy();
  tell(working);
  expect(waves()).toBeTruthy();
  see({ open: true, state: "muted" });
  expect(waves()).toBeNull();
  see({ state: "waiting", wake: "Hey Conch" });
  expect(waves()).toBeNull();
  // A voice that was cut off is gone when the microphone comes back.
  see({ on: true, state: "listening" });
  hear(1);
  see({});
  see({ on: true, state: "listening" });
  expect(heights()).toEqual(flat);
});
it("says how to begin: with the wake word, by speaking, or by the shortcut", async () => {
  await start(EMPTY);
  see({ state: "waiting", wake: "Hey Conch" });
  expect(screen.getByText(/^Say "Hey Conch"/)).toBeTruthy();
  expect(screen.getByRole("button", { name: "Speak" })).toBeTruthy();
  see({ open: true, state: "live", wake: "Hey Conch" });
  expect(screen.getByText(/^The mic is open/)).toBeTruthy();
});
it("leaves the keyboard to the app that an answer is about", async () => {
  await start(asking);
  const allow = screen.getByRole("button", { name: "Allow once" });
  fireEvent.click(allow);
  expect(document.activeElement).not.toBe(entry());
});
it("tells what to say only while a spoken yes counts", async () => {
  await start(asking);
  expect(screen.queryByText(/Or say/)).toBeNull();
  see({ state: "waiting", yes: "yes, approve it" });
  expect(screen.getByText('Or say "yes, approve it".')).toBeTruthy();
  // A yes that was not enough brings a note that says the same.
  see({ state: "waiting", yes: "yes, approve it", notice: "Say more." });
  expect(screen.queryByText(/Or say/)).toBeNull();
  see({ state: "waiting", yes: "yes, approve it" });
  tell(working);
  expect(screen.queryByText(/Or say/)).toBeNull();
});
it("keeps a question on screen with its buttons while the user speaks", async () => {
  await start(asking);
  see({ state: "listening", words: "no" });
  expect(screen.getByRole("button", { name: "Allow once" })).toBeTruthy();
});
it("stops a spoken answer with Escape or the button", async () => {
  await start({ ...EMPTY, state: "done", reply: "Maya asked to meet." });
  act(() => heard.get("computer-talking")!({ payload: true }));
  fireEvent.click(screen.getByRole("button", { name: "Stop" }));
  fireEvent.keyDown(window, { key: "Escape" });
  expect(calls("computer_stop")).toHaveLength(2);
  act(() => heard.get("computer-talking")!({ payload: false }));
  expect(screen.queryByRole("button", { name: "Stop" })).toBeNull();
});
/** Lets time pass, with what it sets off. */
const pass = (seconds: number) =>
  act(() => vi.advanceTimersByTimeAsync(seconds * 1000));
it("clears an answer after the time in the settings", async () => {
  await start(working);
  vi.useFakeTimers();
  linger = 30;
  tell({ ...EMPTY, state: "done", reply: "Tuesday." });
  await pass(29);
  expect(calls("computer_clear")).toHaveLength(0);
  await pass(2);
  expect(calls("computer_clear")).toHaveLength(1);
  // Each answer has its own time, and a task has none.
  tell({ ...EMPTY, state: "done", reply: "Wednesday." });
  await pass(20);
  tell(working);
  await pass(60);
  expect(calls("computer_clear")).toHaveLength(1);
  linger = 0;
  tell({ ...EMPTY, state: "failed", reply: "No network" });
  await pass(3600);
  expect(calls("computer_clear")).toHaveLength(1);
});
it("keeps an answer while the user reads, types, or hears it", async () => {
  await start(working);
  vi.useFakeTimers();
  linger = 15;
  tell({ ...EMPTY, state: "done", reply: "Tuesday." });
  const holds: [() => void, () => void][] = [
    [() => pointer([0, 0]), () => pointer(null)],
    [() => type("and"), () => type("")],
    [
      () => act(() => screen.getByLabelText("Request details").focus()),
      () => act(() => screen.getByLabelText("Request").focus()),
    ],
    [
      () => act(() => heard.get("computer-talking")!({ payload: true })),
      () => act(() => heard.get("computer-talking")!({ payload: false })),
    ],
    [() => see({ open: true, state: "listening" }), () => see({})],
  ];
  for (const [hold, release] of holds) {
    hold();
    await pass(60);
    expect(calls("computer_clear")).toHaveLength(0);
    release();
    await pass(5);
  }
  await pass(11);
  expect(calls("computer_clear")).toHaveLength(1);
});

it("clears an answer after the button that had the keyboard went away", async () => {
  await start(asking);
  vi.useFakeTimers();
  linger = 15;
  act(() => screen.getByRole("button", { name: "Allow once" }).focus());
  tell({ ...EMPTY, state: "done", reply: "Sent." });
  await pass(16);
  expect(calls("computer_clear")).toHaveLength(1);
});

it("keeps the full field text in a keyboard scroll area apart from the approval and its warnings", async () => {
  const fields = [
    "To: robin@example.test",
    "Body: " + "A long line.\n".repeat(60),
  ];
  await start({
    ...asking,
    question: { ...asking.question!, fields, partial: true },
  });
  see({ state: "waiting", yes: "yes, approve it" });
  const approval = within(screen.getByRole("group", { name: "Approval" }));
  const values = approval.getByRole("region", { name: "Window fields" });
  expect(values.tabIndex).toBe(0);
  expect(values.textContent).toBe(fields.join(""));
  for (const item of [
    approval.getByText("Press Send?"),
    approval.getByText("Mail / New Message"),
    approval.getByText("Conch asks because it would send."),
    approval.getByText(/only part of this window/),
    approval.getByText('Or say "yes, approve it".'),
    approval.getByRole("button", { name: "Allow once" }),
    approval.getByRole("button", { name: "Do not allow" }),
  ])
    expect(values.contains(item)).toBe(false);
});
it("shows a window title even when the driver supplied no app name", async () => {
  await start({ ...asking, question: { ...asking.question!, app: "" } });
  expect(screen.getByText("New Message")).toBeTruthy();
});
it("lets the keyboard scroll a long spoken answer", async () => {
  const reply = "This is one long answer. ".repeat(200);
  await start({ ...EMPTY, state: "done", reply });
  const content = screen.getByRole("region", { name: "Request details" });
  expect(content.tabIndex).toBe(0);
  expect(content.textContent).toBe(reply);
  expect(content.contains(entry())).toBe(false);
});

/** The small widget: one line that says what goes on where the user types. */
async function startSmall(state: Board) {
  small = true;
  await start(state);
}
const dots = () => document.querySelector(".dots");
it("is one line when it is small, which says what goes on", async () => {
  await startSmall(EMPTY);
  expect(screen.queryByRole("heading")).toBeNull();
  expect(status()).toBe("Ask Conch");
  see({ state: "waiting", wake: "Hey Conch" });
  expect(status()).toBe('Say "Hey Conch"');
  see({ open: true, state: "muted" });
  expect(status()).toBe("Muted");
  see({ open: true, on: true, state: "live" });
  expect(status()).toBe("Listening");
  expect(dots()).toBeNull();
  see({ on: true, state: "finishing", words: "Open Mail." });
  expect(status()).toBe("One moment");
  // Dots of their own, which bounce, and not the wave of the dictation widget.
  expect(dots()!.className).toBe("dots");
  see({});
  tell(working);
  expect(status()).toBe("Working in Mail");
  expect(dots()).toBeTruthy();
  for (const [phase, text] of [
    ["typing", "Paused while you type"],
    ["speaking", "Paused while you speak"],
    ["dictating", "Paused while you dictate"],
    ["mouse", "Paused while you work"],
  ] as const) {
    tell({ ...working, phase });
    expect(status()).toBe(text);
    expect(dots()).toBeNull();
  }
  tell({ ...working, state: "stopped", phase: null });
  expect(status()).toBe("Stopped");
  tell({ ...EMPTY, state: "done" });
  expect(status()).toBe("Ask a follow-up");
  expect(screen.queryByRole("region", { name: "Request details" })).toBeNull();
});
it("shows neither the words nor the steps when it is small", async () => {
  await startSmall(working);
  expect(screen.queryByText("Press Reply")).toBeNull();
  see({ on: true, state: "listening", words: "Open Mail and" });
  expect(screen.queryByText("Open Mail and")).toBeNull();
  expect(status()).toBe("Listening");
});
it("gives the line to what the user types", async () => {
  await startSmall(working);
  type("no, to Robin");
  expect(screen.queryByRole("status")).toBeNull();
  expect(dots()).toBeNull();
  type("");
  expect(status()).toBe("Working in Mail");
});
it("grows for a question, an answer, and a failure", async () => {
  await startSmall(asking);
  expect(screen.getByRole("heading", { name: "Press Send?" })).toBeTruthy();
  expect(status()).toBe("Type to interrupt");
  expect(dots()).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Allow once" }));
  expect(calls("computer_answer")).toEqual([{ question: 7, yes: true }]);
  tell({ ...EMPTY, state: "done", reply: "Tuesday at 3." });
  expect(screen.getByText("Tuesday at 3.")).toBeTruthy();
  tell({ ...EMPTY, state: "failed", reply: "Maps did not open." });
  expect(screen.getByText("Maps did not open.").className).toBe("error");
  expect(status()).toBe("Ask a follow-up");
  see({ notice: "Conch heard no words. Try again." });
  expect(screen.getByText("Conch heard no words. Try again.")).toBeTruthy();
});
it("asks for the width of its size, and follows a change of it", async () => {
  await startSmall(EMPTY);
  expect(calls("computer_fit").at(-1)).toMatchObject({ small: true });
  act(() =>
    heard.get("computer-look")!({
      payload: { small: false, shortcut: "F5" },
    }),
  );
  expect(screen.getByRole("heading", { name: "Ask Conch" })).toBeTruthy();
  expect(calls("computer_fit").at(-1)).toMatchObject({ small: false });
});
it("sets the words of the user apart from an answer", async () => {
  await start(EMPTY);
  see({ state: "listening", words: "Open Mail and" });
  expect(screen.getByText("Open Mail and").className).toContain("heard");
  see({});
  tell({ ...EMPTY, state: "done", reply: "Opened Mail." });
  expect(screen.getByText("Opened Mail.").className).not.toContain("heard");
});

it("leaves an answer that is on the screen to the screen", async () => {
  vi.useFakeTimers();
  linger = 15;
  for (small of [true, false]) {
    board = {
      ...EMPTY,
      state: "done",
      reply: "It leaves at nine.",
      onscreen: true,
    };
    const { unmount } = render(<Widget />);
    await act(() => vi.advanceTimersByTimeAsync(20_000));
    expect(screen.queryByText("It leaves at nine.")).toBeNull();
    const told = screen.queryByText("The answer is on the screen.");
    expect(told === null).toBe(small);
    // Conch clears it when it leaves the screen.
    expect(ipc).not.toHaveBeenCalledWith("computer_clear");
    // A failure is never there, so the widget still shows it.
    act(() =>
      heard.get("computer-state")!({
        payload: { ...board, state: "failed", onscreen: false },
      }),
    );
    expect(screen.getByText("It leaves at nine.")).toBeTruthy();
    unmount();
    await act(async () => undefined);
  }
});

it("shows what Conch remembered and takes it back", async () => {
  for (small of [true, false]) {
    board = {
      ...EMPTY,
      state: "done",
      reply: "Got it.",
      onscreen: true,
      saved: "You take the 9:10",
    };
    const { unmount } = render(<Widget />);
    expect(
      await screen.findByText(/Remembered: You take the 9:10/),
    ).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Undo" }));
    expect(ipc).toHaveBeenLastCalledWith("computer_forget", undefined);
    unmount();
    await act(async () => undefined);
  }
});
it("moves with the pointer from all of it but its controls and text", async () => {
  await startSmall(EMPTY);
  const moves = () => calls("computer_drag").length;
  const shell = document.querySelector(".shell")!;
  fireEvent.mouseDown(shell, { button: 0, screenX: 5, screenY: 5 });
  expect(moves()).toBe(1);
  fireEvent.mouseDown(shell, { button: 2 });
  expect(moves()).toBe(1);
  // The empty field moves it too, and a click without a move goes into the field.
  const empty = document.querySelector(".hint")!;
  fireEvent.mouseDown(empty, { button: 0, screenX: 40, screenY: 20 });
  expect(moves()).toBe(2);
  fireEvent.click(empty, { detail: 1, screenX: 40, screenY: 20 });
  expect(document.activeElement).toBe(entry());
  expect(calls("computer_release")).toHaveLength(0);
  fireEvent.mouseDown(entry(), { button: 0 });
  fireEvent.mouseDown(screen.getByRole("button", { name: "Speak" }), {
    button: 0,
  });
  expect(moves()).toBe(2);
  // A move gives the keyboard back, also when the button goes up outside, and the click that
  // ends it goes nowhere, even back where it began.
  fireEvent.mouseDown(empty, { button: 0, screenX: 40, screenY: 20 });
  const given = calls("computer_release").length;
  act(() => {
    window.dispatchEvent(new CustomEvent("conch-dragged"));
  });
  expect(calls("computer_release")).toHaveLength(given + 1);
  expect(document.activeElement).toBe(document.body);
  fireEvent.click(empty, { detail: 1, screenX: 40, screenY: 20 });
  expect(document.activeElement).toBe(document.body);
  cleanup();
  ipc.mockClear();
  small = false;
  await start({ ...EMPTY, state: "done", reply: "Tuesday at 3." });
  fireEvent.mouseDown(screen.getByRole("heading"), { button: 0 });
  expect(moves()).toBe(1);
  fireEvent.mouseDown(screen.getByText("Tuesday at 3."), { button: 0 });
  expect(moves()).toBe(1);
});
/** What macOS tells the page about the pointer, which WebKit misses while Conch is in back. */
const pointer = (at: [number, number] | null) =>
  act(() => {
    window.dispatchEvent(new CustomEvent("conch-near", { detail: at }));
  });
it("shows its close button only while macOS has the pointer over it", async () => {
  await startSmall(EMPTY);
  const widget = document.querySelector(".widget")!;
  const near = () => widget.classList.contains("near");
  // WebKit keeps the pointer where it was when the widget went away.
  fireEvent.pointerEnter(document.querySelector("main")!);
  fireEvent.mouseMove(document.querySelector("main")!);
  expect(near()).toBe(false);
  pointer([0, 0]);
  expect(near()).toBe(true);
  fireEvent.click(screen.getByRole("button", { name: "Hide widget" }));
  expect(near()).toBe(false);
  pointer([0, 0]);
  pointer(null);
  expect(near()).toBe(false);
});
it("marks the button that macOS has the pointer over, and no other", async () => {
  await startSmall(EMPTY);
  const speak = screen.getByRole("button", { name: "Speak" });
  const hide = screen.getByRole("button", { name: "Hide widget" });
  const marked = () => [...document.querySelectorAll("[data-hover]")];
  pointer([340, 34]);
  expect(marked()).toEqual([speak]);
  pointer([358, 12]);
  expect(marked()).toEqual([hide]);
  // The shell is no button.
  pointer([24, 34]);
  expect(marked()).toEqual([]);
  // A press turns the microphone into a stop under the pointer.
  pointer([340, 34]);
  see({ state: "listening", on: true });
  expect(marked()).toEqual([screen.getByRole("button", { name: "Stop" })]);
  pointer(null);
  expect(marked()).toEqual([]);
});
it("marks what scrolls under a pointer that stands still", async () => {
  await start(asking);
  const allow = screen.getByRole("button", { name: "Allow once" });
  const refuse = screen.getByRole("button", { name: "Do not allow" });
  const marked = () => [...document.querySelectorAll("[data-hover]")];
  let under = allow;
  const found = vi
    .spyOn(document, "elementFromPoint")
    .mockImplementation(() => under);
  pointer([60, 200]);
  expect(marked()).toEqual([allow]);
  under = refuse;
  fireEvent.scroll(screen.getByLabelText("Request details"));
  expect(marked()).toEqual([refuse]);
  pointer(null);
  fireEvent.scroll(screen.getByLabelText("Request details"));
  expect(marked()).toEqual([]);
  found.mockRestore();
});
it.each([true, false])(
  "says that it also hears what the Mac plays, until the user allows or refuses (small: %s)",
  async (little) => {
    small = little;
    await start(EMPTY);
    const said = () =>
      screen.queryByText("Conch also hears what your Mac plays.");
    see({ state: "live", open: true, on: true });
    expect(said()).toBeNull();
    see({ state: "live", open: true, on: true, echoes: true });
    expect(said()).toBeTruthy();
    // Its Allow would be mistaken for the answer to a question.
    tell(asking);
    expect(said()).toBeNull();
    tell(EMPTY);
    expect(said()).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Allow System audio" }));
    expect(calls("computer_sound")).toHaveLength(1);
    expect(said()).toBeTruthy();
    fireEvent.click(screen.getByRole("button", { name: "Not now" }));
    expect(said()).toBeNull();
    see({ state: "live", open: true, on: true });
    see({ state: "live", open: true, on: true, echoes: true });
    expect(said()).toBeNull();
  },
);

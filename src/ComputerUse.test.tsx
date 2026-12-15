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
import type { ComputerUse, Needs, View } from "./types";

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
};
const saved: ComputerUse = {
  enabled: false,
  shortcut: "CommandOrControl+Shift+KeyK",
  model: "claude-opus-5-5",
  access: "sensitive",
  apps: [],
};
let needs = all;
const command =
  vi.fn<(name: string, args?: Record<string, unknown>) => Promise<boolean>>();
const changed = vi.fn();
beforeEach(() => {
  needs = all;
  command.mockReset().mockResolvedValue(true);
  changed.mockReset();
  ipc.mockReset();
  ipc.mockImplementation(async () => needs);
});
afterEach(() => {
  cleanup();
  vi.useRealTimers();
});
function Page({ stored }: { stored: ComputerUse }) {
  const [draft, setDraft] = useState(stored);
  const view = {
    settings: { computer_use: stored },
    claude_models: [
      { id: "claude-sonnet-5-5", label: "Claude Sonnet 5.5" },
      { id: "claude-opus-5-5", label: "Claude Opus 5.5" },
    ],
  } as unknown as View;
  return (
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
  );
}
const open = async (stored: Partial<ComputerUse> = {}) => {
  render(<Page stored={{ ...saved, ...stored }} />);
  await act(async () => undefined);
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
  };
  await open();
  expect(toggle().disabled).toBe(true);
  expect(button("Turn on computer use").disabled).toBe(true);
  expect(button("Allow Accessibility").disabled).toBe(true);
  expect(screen.getByText(/Install Claude Code and sign in/)).toBeTruthy();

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
  const asked = ipc.mock.calls.length;
  await act(() => vi.advanceTimersByTimeAsync(30_000));
  expect(ipc.mock.calls).toHaveLength(asked);
});
it("asks once at a time and offers another check when one fails", async () => {
  vi.useFakeTimers();
  needs = { ...all, screen: false };
  await open();
  let fail = () => {};
  ipc.mockImplementation(
    () => new Promise((_, reject) => (fail = () => reject("no answer"))),
  );
  ipc.mockClear();
  await act(() => vi.advanceTimersByTimeAsync(12_000));
  cleanup();
  await open();
  expect(ipc).toHaveBeenCalledTimes(1);
  await act(async () => fail());
  expect(screen.getByRole("alert").textContent).toContain("could not check");
  ipc.mockImplementation(async () => all);
  await act(async () => fireEvent.click(button("Check again")));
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
  expect(ipc.mock.calls.every(([name]) => name === "computer_needs")).toBe(
    true,
  );
  expect(command).not.toHaveBeenCalled();
});

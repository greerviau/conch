import { afterEach, beforeEach, it, expect, vi } from "vitest";
import {
  render,
  screen,
  fireEvent,
  cleanup,
  waitFor,
  within,
} from "@testing-library/react";
import { History } from "./History";
const ipc = vi.hoisted(() => vi.fn());
vi.mock("@tauri-apps/api/core", () => ({ invoke: ipc }));
const BASE = 1_700_000_000;
type Item = { id: number; created: number; text: string; raw: string };
let items: Item[] = [];
const entry = (id: number, text: string, raw = text): Item => ({
  id,
  created: BASE + id * 60,
  text,
  raw,
});
const respond = async (
  name: string,
  args?: { query: string; offset: number; limit: number; id: number },
) => {
  if (name === "history_page") {
    const q = args!.query.toLowerCase();
    const match = items.filter((i) => i.text.toLowerCase().includes(q));
    return {
      total: match.length,
      items: match.slice(args!.offset, args!.offset + args!.limit),
    };
  }
  if (name === "history_delete") items = items.filter((i) => i.id !== args!.id);
  if (name === "history_clear") items = [];
};
beforeEach(() => {
  ipc.mockReset();
  items = [
    entry(2, "open main.rs", "um open main dot rs"),
    entry(1, "fetchUserProfile"),
  ];
  ipc.mockImplementation(respond);
});
afterEach(cleanup);
const open = (props: Partial<Parameters<typeof History>[0]> = {}) =>
  render(
    <History
      enabled={true}
      keep={true}
      onKeep={vi.fn()}
      revision={2}
      {...props}
    />,
  );
it("lists the saved results newest first with the time they were delivered", async () => {
  open();
  expect(await screen.findByText("open main.rs")).toBeTruthy();
  expect(screen.getByText("fetchUserProfile")).toBeTruthy();
  expect(screen.getByText("1-2 of 2 entries")).toBeTruthy();
  expect(screen.getByText(new Date((BASE + 120) * 1000).toLocaleString()));
  expect(ipc).toHaveBeenCalledWith("history_page", {
    query: "",
    offset: 0,
    limit: 50,
  });
  const text = document.body.textContent ?? "";
  expect(text.indexOf("open main.rs")).toBeLessThan(
    text.indexOf("fetchUserProfile"),
  );
});
it("says history is off when nothing was saved and offers the Keep history switch", async () => {
  items = [];
  const onKeep = vi.fn();
  open({ enabled: false, keep: false, revision: 0, onKeep });
  expect(await screen.findByText("History is off")).toBeTruthy();
  fireEvent.click(
    screen.getByRole("checkbox", { name: "Keep history of results" }),
  );
  expect(onKeep).toHaveBeenCalledWith(true);
});
it("keeps showing older entries while history is off and says new results are not saved", async () => {
  open({ enabled: false, keep: false });
  expect(await screen.findByText("open main.rs")).toBeTruthy();
  expect(screen.getByText(/New results are not saved/)).toBeTruthy();
});
it("says nothing was saved yet when history is on and empty", async () => {
  items = [];
  open({ revision: 0 });
  expect(await screen.findByText("No results saved yet")).toBeTruthy();
});
it("copies the result or the raw transcript of one entry", async () => {
  open();
  await screen.findByText("open main.rs");
  fireEvent.click(screen.getAllByRole("button", { name: "Copy" })[0]);
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("history_copy", { id: 2, raw: false }),
  );
  fireEvent.click(screen.getAllByRole("button", { name: "Copy raw" })[0]);
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("history_copy", { id: 2, raw: true }),
  );
  // The second entry's raw transcript equals its text, so it offers no second copy.
  expect(screen.getAllByRole("button", { name: "Copy raw" })).toHaveLength(1);
  expect(await screen.findByText("Copied the raw transcript")).toBeTruthy();
});
it("dismisses a notice and an error", async () => {
  open();
  await screen.findByText("open main.rs");
  fireEvent.click(screen.getAllByRole("button", { name: "Copy" })[0]);
  await screen.findByText("Copied");
  fireEvent.click(screen.getByRole("button", { name: "Dismiss" }));
  expect(screen.queryByText("Copied")).toBeNull();
  ipc.mockRejectedValueOnce("Cannot copy");
  fireEvent.click(screen.getAllByRole("button", { name: "Copy" })[0]);
  const alert = await screen.findByRole("alert");
  fireEvent.click(within(alert).getByRole("button", { name: "Dismiss" }));
  expect(screen.queryByRole("alert")).toBeNull();
});
it("deletes one entry and reloads the list", async () => {
  open();
  await screen.findByText("open main.rs");
  fireEvent.click(screen.getAllByRole("button", { name: "Delete" })[0]);
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("history_delete", { id: 2 }),
  );
  await waitFor(() => expect(screen.queryByText("open main.rs")).toBeNull());
  expect(screen.getByText("fetchUserProfile")).toBeTruthy();
});
it("clears every entry only after a second click confirms it", async () => {
  open();
  await screen.findByText("open main.rs");
  fireEvent.click(screen.getByRole("button", { name: "Clear history" }));
  expect(ipc).not.toHaveBeenCalledWith("history_clear", undefined);
  expect(screen.getByText("Delete all 2 entries?")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.queryByText("Delete all 2 entries?")).toBeNull();
  fireEvent.click(screen.getByRole("button", { name: "Clear history" }));
  fireEvent.click(screen.getByRole("button", { name: "Delete all" }));
  await waitFor(() =>
    expect(ipc).toHaveBeenCalledWith("history_clear", undefined),
  );
  expect(await screen.findByText("No results saved yet")).toBeTruthy();
});
it("searches from the first page", async () => {
  open();
  await screen.findByText("open main.rs");
  fireEvent.change(screen.getByLabelText("Search history"), {
    target: { value: "FETCH" },
  });
  expect(await screen.findByText("1-1 of 1 matches")).toBeTruthy();
  expect(screen.queryByText("open main.rs")).toBeNull();
  expect(ipc).toHaveBeenLastCalledWith("history_page", {
    query: "FETCH",
    offset: 0,
    limit: 50,
  });
});
it("moves between pages of 50", async () => {
  items = Array.from({ length: 60 }, (_, i) =>
    entry(60 - i, `entry ${60 - i}`),
  );
  open({ revision: 60 });
  expect(await screen.findByText("1-50 of 60 entries")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Next" }));
  expect(await screen.findByText("51-60 of 60 entries")).toBeTruthy();
  expect(ipc).toHaveBeenLastCalledWith(
    "history_page",
    expect.objectContaining({ offset: 50 }),
  );
  expect(
    (screen.getByRole("button", { name: "Next" }) as HTMLButtonElement)
      .disabled,
  ).toBe(true);
});
it("reloads when a new result is saved", async () => {
  const view = open();
  await screen.findByText("open main.rs");
  items = [entry(3, "brand new result"), ...items];
  view.rerender(
    <History enabled={true} keep={true} onKeep={vi.fn()} revision={3} />,
  );
  expect(await screen.findByText("brand new result")).toBeTruthy();
});
it("shows a failed load", async () => {
  ipc.mockRejectedValue("Cannot read history");
  open();
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.getByText("Cannot read history")).toBeTruthy();
});
it("warns that Clear history also deletes entries a search hides", async () => {
  open();
  await screen.findByText("open main.rs");
  fireEvent.change(screen.getByLabelText("Search history"), {
    target: { value: "FETCH" },
  });
  await screen.findByText("1-1 of 1 matches");
  fireEvent.click(screen.getByRole("button", { name: "Clear history" }));
  expect(
    screen.getByText(
      "Delete all entries, including those that do not match this search?",
    ),
  ).toBeTruthy();
  expect(screen.queryByText("Delete all 1 entries?")).toBeNull();
});
it("retries a page that failed to load when Next is clicked again", async () => {
  items = Array.from({ length: 60 }, (_, i) =>
    entry(60 - i, `entry ${60 - i}`),
  );
  open({ revision: 60 });
  await screen.findByText("1-50 of 60 entries");
  let failures = 1;
  ipc.mockImplementation(async (name: string, args?: never) => {
    if (failures-- > 0) throw "Cannot read history";
    return respond(name, args);
  });
  fireEvent.click(screen.getByRole("button", { name: "Next" }));
  expect(await screen.findByRole("alert")).toBeTruthy();
  fireEvent.click(screen.getByRole("button", { name: "Next" }));
  expect(await screen.findByText("51-60 of 60 entries")).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
});
it("describes what is saved now until Save changes applies the switch", async () => {
  const { unmount } = open({ enabled: true, keep: false });
  expect(
    await screen.findByText(
      "Conch still saves each result. Save changes to turn history off.",
    ),
  ).toBeTruthy();
  unmount();
  open({ enabled: false, keep: true });
  expect(
    await screen.findByText(
      "New results are not saved yet. Save changes to turn history on.",
    ),
  ).toBeTruthy();
});
it("starts the matches of a search at the top", async () => {
  open();
  const list = () => screen.getByText("open main.rs").closest(".scroll")!;
  await screen.findByText("open main.rs");
  list().scrollTop = 400;
  fireEvent.change(screen.getByLabelText("Search history"), {
    target: { value: "main" },
  });
  await screen.findByText("1-1 of 1 matches");
  expect(list().scrollTop).toBe(0);
});

it("groups the copy and delete actions by delivery time", async () => {
  open();
  const stamp = new Date((BASE + 120) * 1000).toLocaleString();
  const actions = within(await screen.findByRole("group", { name: stamp }));
  expect(actions.getByRole("button", { name: "Copy raw" })).toBeTruthy();
  expect(actions.getByRole("button", { name: "Delete" })).toBeTruthy();
});

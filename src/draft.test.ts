import { expect, it } from "vitest";
import { rebase } from "./draft";
import type { Settings } from "./types";

const profile = (id: string, language: string, recognizer: string) => ({
  id,
  language,
  recognizer,
  name: id,
});
const settings = (...profiles: ReturnType<typeof profile>[]) =>
  ({ profiles, hotkey: "F5" }) as unknown as Settings;

it("takes a saved change and keeps every unsaved edit, also of the same value", () => {
  const base = { ...settings(), hotkey: "F5", auto_paste: true };
  const draft = { ...base, auto_paste: false };
  const saved = { ...base, hotkey: "F6" };
  expect(rebase(base, draft, saved)).toEqual({ ...draft, hotkey: "F6" });
  const other = { ...base, hotkey: "F7" };
  expect(rebase(base, other, saved).hotkey).toBe("F7");
});
it("takes the language and the model of a profile from the same side", () => {
  const base = settings(profile("a", "en", "tiny.en"));
  const french = settings(profile("a", "fr", "base"));
  const small = settings(profile("a", "en", "small.en"));
  expect(rebase(base, small, french)).toEqual(small);
  expect(rebase(base, french, small)).toEqual(french);
  expect(rebase(base, base, french)).toEqual(french);
});

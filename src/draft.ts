import type { Settings } from "./types";

const isObject = (value: unknown): value is Record<string, unknown> =>
  typeof value === "object" && value !== null && !Array.isArray(value);

/** Whether two settings values are the same, in any key order. */
export function same(a: unknown, b: unknown): boolean {
  if (Array.isArray(a) && Array.isArray(b))
    return a.length === b.length && a.every((item, i) => same(item, b[i]));
  if (isObject(a) && isObject(b)) {
    const keys = Object.keys(a);
    return (
      keys.length === Object.keys(b).length &&
      keys.every((key) => key in b && same(a[key], b[key]))
    );
  }
  return a === b;
}

/** Repositories and profiles match by id. Mappings and plain values have none, so they match whole. */
const matches = (a: unknown, b: unknown) =>
  isObject(a) && isObject(b) && "id" in a && "id" in b
    ? a.id === b.id
    : same(a, b);

const PAIR = ["language", "recognizer"];

function merge(base: unknown, draft: unknown, saved: unknown): unknown {
  if (same(base, saved)) return draft;
  if (same(base, draft)) return saved;
  if (Array.isArray(base) && Array.isArray(draft) && Array.isArray(saved)) {
    const find = (list: unknown[], item: unknown) =>
      list.find((other) => matches(other, item));
    const kept = draft.flatMap((item) => {
      const before = find(base, item);
      const now = find(saved, item);
      if (before === undefined) return [item];
      return now === undefined ? [] : [merge(before, item, now)];
    });
    const added = saved.filter(
      (item) =>
        find(base, item) === undefined && find(draft, item) === undefined,
    );
    return [...kept, ...added];
  }
  if (isObject(base) && isObject(draft) && isObject(saved)) {
    const merged = Object.fromEntries(
      [...new Set([...Object.keys(draft), ...Object.keys(saved)])].map(
        (key) => [key, merge(base[key], draft[key], saved[key])],
      ),
    );
    // A model is offered for some languages only, so the two come from the same side.
    const edited = PAIR.some((key) => !same(base[key], draft[key]));
    for (const key of PAIR)
      if (key in draft) merged[key] = (edited ? draft : saved)[key];
    return merged;
  }
  return draft;
}

/**
 * `draft` with the changes between two saved settings applied. Its unsaved edits stay, also
 * where the saved settings changed the same value.
 */
export const rebase = (base: Settings, draft: Settings, saved: Settings) =>
  merge(base, draft, saved) as Settings;

/** Whether two settings hold the same choices. The order of a profile's repositories is none. */
export function unchanged(a: Settings, b: Settings) {
  const plain = (settings: Settings) => ({
    ...settings,
    profiles: settings.profiles.map((profile) => ({
      ...profile,
      repositories: [...profile.repositories].sort(),
    })),
  });
  return same(plain(a), plain(b));
}

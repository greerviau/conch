import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { rebase, same } from "./draft";
import type { Settings, View } from "./types";

/** How often the window asks the backend for the view, in milliseconds. */
const POLL = 700;
/** How often it asks while it is hidden. */
const HIDDEN_POLL = 5000;

/** What `save_settings` answers when the settings it was based on are no longer the saved ones. */
const CHANGED = "The settings changed during the save. Save again.";
/** How often a save starts again after that answer. */
const RETRIES = 3;

type Edit = (settings: Settings) => Settings;

/**
 * The view the backend returns and the draft of its settings. When the saved settings change,
 * the draft takes that change and keeps its unsaved edits.
 *
 * `save_settings` writes every setting, so those calls run in `queue`, one at a time, and the
 * backend refuses one made from settings that are no longer the saved ones. Commands that
 * change one thing in the backend need neither.
 */
export function useSettings(
  /** Receives each failed refresh, with whether the one before it failed too. */
  onRefreshError: (error: unknown, repeated: boolean) => void,
) {
  const [view, setView] = useState<View>();
  const [draft, setDraftState] = useState<Settings>();
  const [saving, setSaving] = useState(false);
  const now = useRef<{
    view?: View;
    draft?: Settings;
    /** The latest settings known to be saved. The view follows with the next refresh. */
    saved?: Settings;
    /** Whether the draft is being saved. The window then keeps the settings it shows, because
     * a view can hold the saved draft before `save` can compare it with later edits. */
    saving: boolean;
  }>({ saving: false }).current;
  // The view on screen as JSON, so a poll that returns the same view renders nothing.
  const shown = useRef("");
  const queue = useRef<Promise<unknown>>(Promise.resolve());
  // Views in the order they were asked for, so an older one never replaces a newer one.
  const asked = useRef(0);
  const oldest = useRef(0);
  const refreshFailed = useRef(false);

  const show = useCallback(
    (next: View) => {
      now.view = next;
      const serialized = JSON.stringify(next);
      if (serialized === shown.current) return;
      shown.current = serialized;
      setView(next);
    },
    [now],
  );
  const setDraft = useCallback(
    (next: Settings | Edit) => {
      if (typeof next === "function" && !now.draft) return;
      now.draft = typeof next === "function" ? next(now.draft!) : next;
      setDraftState(now.draft);
    },
    [now],
  );
  /** Takes the settings of `view` as the saved ones. The draft's edits are those made to `base`. */
  const take = useCallback(
    (view: View, base: Settings) => {
      show(view);
      if (!same(base, view.settings))
        setDraft((d) => rebase(base, d, view.settings));
    },
    [show, setDraft],
  );
  const report = useRef(onRefreshError);
  useEffect(() => {
    report.current = onRefreshError;
  });
  const reload = useCallback(async () => {
    const turn = ++asked.current;
    try {
      const next = await invoke<View>("view");
      if (turn < oldest.current) return;
      oldest.current = turn;
      refreshFailed.current = false;
      now.saved = next.settings;
      if (!now.view) {
        show(next);
        setDraft(next.settings);
      } else {
        const { settings } = now.view;
        take(now.saving ? { ...next, settings } : next, settings);
      }
    } catch (error) {
      if (turn < oldest.current) return;
      report.current(error, refreshFailed.current);
      refreshFailed.current = true;
    }
  }, [now, show, setDraft, take]);

  useEffect(() => {
    void reload();
    // A hidden window shows nothing, so it asks rarely. The backend still reads the
    // permissions on each request and logs a change within HIDDEN_POLL.
    let last = Date.now();
    const timer = window.setInterval(() => {
      if (document.hidden && Date.now() - last < HIDDEN_POLL) return;
      last = Date.now();
      void reload();
    }, POLL);
    const visible = () => {
      if (document.hidden) return;
      last = Date.now();
      void reload();
    };
    document.addEventListener("visibilitychange", visible);
    return () => {
      window.clearInterval(timer);
      document.removeEventListener("visibilitychange", visible);
    };
  }, [reload]);

  /**
   * Saves what `edit` makes of the saved settings, after the saves before it. The menu bar can
   * change them after this window read them; the edit then starts again from the new ones.
   */
  const write = (edit: Edit) => {
    const turn = queue.current.then(async () => {
      let before = now.saved!;
      for (let tries = 0; ; tries++) {
        const settings = edit(before);
        try {
          await invoke("save_settings", { before, settings });
          // A view asked for before now can hold the settings from before.
          oldest.current = asked.current + 1;
          now.saved = settings;
          return settings;
        } catch (error) {
          if (error !== CHANGED || tries === RETRIES) throw error;
          before = (await invoke<View>("view")).settings;
        }
      }
    });
    queue.current = turn.catch(() => undefined);
    return turn;
  };
  /** Makes one change to the saved settings and leaves the draft's edits unsaved. */
  const change = async (edit: Edit) => {
    await write(edit);
    // The window takes the change at once, so the draft does not mistake it for an unsaved
    // edit when the refresh fails. It can show later settings than this save wrote, so it
    // takes only the change. While the draft is being saved, `save` does this.
    if (!now.saving) {
      const { settings } = now.view!;
      take({ ...now.view!, settings: edit(settings) }, settings);
    }
    await reload();
  };
  /** Saves the draft as it is now. An edit made meanwhile stays unsaved. */
  const save = async () => {
    const base = now.view!.settings;
    const clicked = now.draft!;
    setSaving((now.saving = true));
    try {
      const settings = await write((saved) => rebase(base, clicked, saved));
      take({ ...now.view!, settings }, clicked);
    } finally {
      setSaving((now.saving = false));
      void reload();
    }
  };
  return { view, draft, setDraft, saving, reload, change, save };
}

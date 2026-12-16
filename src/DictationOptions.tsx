import { ShortcutRecorder } from "./Setup";
import { Group, Row, Scroll, Toggle } from "./ui";
import type { Settings, View } from "./types";

/** The settings that only dictation uses. They apply to every profile. */
export function DictationOptions({
  view,
  draft,
  onChange,
  command,
  onCapture,
}: {
  view: View;
  /** The draft settings; changes wait for Save changes. */
  draft: Settings;
  onChange: (patch: Partial<Settings>) => void;
  /** Runs a backend command and reports whether it succeeded. */
  command: (name: string, args?: Record<string, unknown>) => Promise<boolean>;
  /** Pauses the shortcuts while the user presses a new one. */
  onCapture: (active: boolean) => Promise<void>;
}) {
  return (
    <Scroll>
      <Group title="Recording">
        <Row title="Shortcut">
          <ShortcutRecorder
            value={view.settings.hotkey}
            mac={view.platform === "macos"}
            onCapture={onCapture}
            onChange={(hotkey) => void command("set_hotkey", { hotkey })}
          />
        </Row>
        {!view.shortcuts_available && (
          <p className="error">
            Global shortcuts are unavailable on this desktop. Use the recording
            controls.
          </p>
        )}
        <Row title="Activation">
          <select
            aria-label="Activation"
            value={draft.activation}
            onChange={(e) => onChange({ activation: e.target.value })}
          >
            <option value="push">Push-to-talk</option>
            <option value="toggle">Toggle recording</option>
          </select>
        </Row>
        <Row title="Floating indicator">
          <Toggle
            label="Floating indicator"
            checked={draft.show_overlay}
            onChange={(show_overlay) => onChange({ show_overlay })}
          />
        </Row>
      </Group>
      <Group title="Delivery">
        <Row
          title="Automatic paste"
          note={draft.auto_paste ? undefined : "Conch only copies the result."}
        >
          <Toggle
            label="Automatic paste"
            checked={draft.auto_paste}
            onChange={(auto_paste) => onChange({ auto_paste })}
          />
        </Row>
      </Group>
    </Scroll>
  );
}

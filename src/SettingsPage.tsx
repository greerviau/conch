import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Logs } from "./Logs";
import { PasteAccess } from "./PasteAccess";
import { ShortcutRecorder } from "./Setup";
import { Updates } from "./Updates";
import { PageHead, Row, Scroll, SubPages, Toggle } from "./ui";
import type { Settings, View } from "./types";

export const SETTINGS_TABS = ["Recording", "General", "Logs"] as const;
export type SettingsTab = (typeof SETTINGS_TABS)[number];

export function SettingsPage({
  tab,
  onTab,
  view,
  draft,
  onChange,
  command,
  onCapture,
}: {
  tab: SettingsTab;
  onTab: (tab: SettingsTab) => void;
  view: View;
  /** The draft settings; changes wait for Save changes. */
  draft: Settings;
  onChange: (patch: Partial<Settings>) => void;
  /** Runs a backend command and reports whether it succeeded. */
  command: (name: string, args?: Record<string, unknown>) => Promise<boolean>;
  /** Pauses the recording shortcut while the user presses a new one. */
  onCapture: (active: boolean) => Promise<void>;
}) {
  return (
    <>
      <PageHead title="Settings" />
      <SubPages
        label="Settings pages"
        names={SETTINGS_TABS}
        value={tab}
        onChange={onTab}
      />
      {tab === "Recording" && (
        <Scroll>
          <Recording
            view={view}
            draft={draft}
            onChange={onChange}
            command={command}
            onCapture={onCapture}
          />
        </Scroll>
      )}
      {tab === "General" && (
        <Scroll>
          <h2>Updates</h2>
          <div className="rows">
            <Row
              title="Automatic checks"
              note="Look for a new release shortly after launch and then daily."
            >
              <Toggle
                label="Check for updates automatically"
                checked={draft.check_updates}
                onChange={(check_updates) => onChange({ check_updates })}
              />
            </Row>
            <Updates
              version={view.version}
              update={view.update}
              busy={view.phase !== "idle"}
              onCheck={() => void command("check_update")}
              onInstall={() => void command("install_update")}
            />
          </div>

          <p className="note">
            Core dictation works offline after a model download.
          </p>
          <details>
            <summary>Licenses and acknowledgments</summary>
            <p className="note">
              whisper.cpp, llama.cpp, and the Whisper models converted from
              OpenAI's weights use the MIT license. S1-mini by Superwhisper uses
              Apache 2.0 with an additional naming condition. Model LICENSE and
              NOTICE files ship with Conch.
            </p>
          </details>
        </Scroll>
      )}
      {tab === "Logs" && <Logs revision={view.logs_revision} />}
    </>
  );
}

function Recording({
  view,
  draft,
  onChange,
  command,
  onCapture,
}: Pick<
  Parameters<typeof SettingsPage>[0],
  "view" | "draft" | "onChange" | "command" | "onCapture"
>) {
  const [microphones, setMicrophones] = useState<string[]>();
  useEffect(() => {
    invoke<string[]>("microphones")
      .then((names) => setMicrophones(Array.isArray(names) ? names : []))
      .catch(() => setMicrophones([]));
  }, []);
  return (
    <>
      <h2>Dictation</h2>
      <div className="rows">
        <Row
          title="Shortcut"
          note="Works in any app. Click Change shortcut, then press a key or a key combination."
        >
          <ShortcutRecorder
            value={draft.hotkey}
            mac={view.platform === "macos"}
            onCapture={onCapture}
            onChange={async (hotkey) => {
              if (await command("set_hotkey", { hotkey })) onChange({ hotkey });
            }}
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
        <Row
          title="Microphone"
          note={
            draft.microphone === ""
              ? "Follows the input your system uses, including when you switch it."
              : microphones && !microphones.includes(draft.microphone)
                ? `${draft.microphone} is not connected. Conch uses the system input until it returns.`
                : "Always uses this device. If it is unplugged, Conch uses the system input."
          }
        >
          <select
            aria-label="Microphone"
            value={draft.microphone}
            onChange={(e) => onChange({ microphone: e.target.value })}
          >
            <option value="">System default</option>
            {[
              ...(microphones ?? []),
              ...(draft.microphone !== "" &&
              !(microphones ?? []).includes(draft.microphone)
                ? [draft.microphone]
                : []),
            ].map((name) => (
              <option key={name} value={name}>
                {name}
              </option>
            ))}
          </select>
        </Row>
        <Row
          title="Automatic paste"
          note={
            draft.auto_paste
              ? "Conch pastes the result into the focused text field and also copies it."
              : "Conch only copies the result to the clipboard. Paste it yourself."
          }
        >
          <Toggle
            label="Automatic paste"
            checked={draft.auto_paste}
            onChange={(auto_paste) => onChange({ auto_paste })}
          />
        </Row>
        <Row
          title="Floating indicator"
          note="Show a floating recording indicator over other apps."
        >
          <Toggle
            label="Floating indicator"
            checked={draft.show_overlay}
            onChange={(show_overlay) => onChange({ show_overlay })}
          />
        </Row>
      </div>

      <h2>Permissions</h2>
      <div className="rows">
        <Row
          title="Microphone"
          note={
            view.microphone === "system"
              ? "Your system manages microphone access. Check its privacy settings if recording fails."
              : view.microphone === "granted"
                ? "Ready to record"
                : view.microphone === "denied"
                  ? "Permission denied"
                  : "Not checked yet"
          }
        >
          {view.platform === "macos" && view.microphone !== "granted" && (
            <button onClick={() => void command("request_microphone")}>
              Check microphone access
            </button>
          )}
        </Row>
        <div className="row stack">
          <div className="row-text">
            <b>Paste permission</b>
          </div>
          {view.platform === "macos" ? (
            <PasteAccess
              granted={view.accessibility}
              path={view.installation_path}
              busy={view.phase !== "idle" || view.downloading}
              onOpen={() => void command("request_accessibility")}
              onRepair={() => command("repair_accessibility")}
              onRestart={() => void command("restart_for_accessibility")}
            />
          ) : (
            <p>
              {view.platform === "linux"
                ? "Conch copies the result; paste manually into the receiving app."
                : "Windows UI Automation checks eligible editable controls."}
            </p>
          )}
          <p className="note">
            {view.platform === "macos"
              ? "After enabling Conch, return here to check the status. Local app updates can require removing and re-adding Conch in Accessibility settings."
              : "Windows, X11, and Wayland behavior requires platform validation."}
          </p>
        </div>
      </div>
    </>
  );
}

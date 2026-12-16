import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Logs } from "./Logs";
import { PasteAccess } from "./PasteAccess";
import { Updates } from "./Updates";
import { PageHead, Row, Scroll, SubPages, Toggle } from "./ui";
import type { Settings, View } from "./types";

export const SETTINGS_TABS = ["General", "Logs"] as const;
export type SettingsTab = (typeof SETTINGS_TABS)[number];

export function SettingsPage({
  tab,
  onTab,
  view,
  draft,
  onChange,
  command,
}: {
  tab: SettingsTab;
  onTab: (tab: SettingsTab) => void;
  view: View;
  /** The draft settings; changes wait for Save changes. */
  draft: Settings;
  onChange: (patch: Partial<Settings>) => void;
  /** Runs a backend command and reports whether it succeeded. */
  command: (name: string, args?: Record<string, unknown>) => Promise<boolean>;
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
      {tab === "General" && (
        <Scroll>
          <Devices
            view={view}
            draft={draft}
            onChange={onChange}
            command={command}
          />
          <h2>Updates</h2>
          <div className="rows">
            <Row title="Automatic checks">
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

/** The microphone that all of Conch uses, and what macOS lets Conch do. */
function Devices({
  view,
  draft,
  onChange,
  command,
}: Pick<
  Parameters<typeof SettingsPage>[0],
  "view" | "draft" | "onChange" | "command"
>) {
  const [microphones, setMicrophones] = useState<string[]>();
  useEffect(() => {
    invoke<string[]>("microphones")
      .then((names) => setMicrophones(Array.isArray(names) ? names : []))
      .catch(() => setMicrophones([]));
  }, []);
  return (
    <>
      <h2>Microphone</h2>
      <div className="rows">
        <Row
          title="Microphone"
          note={
            draft.microphone !== "" &&
            microphones &&
            !microphones.includes(draft.microphone)
              ? `${draft.microphone} is not connected. Conch uses the system input until it returns.`
              : undefined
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
      </div>

      <h2>Permissions</h2>
      <div className="rows">
        <Row
          title="Microphone"
          note={
            view.microphone === "system"
              ? "Managed by your system"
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
        </div>
      </div>
    </>
  );
}

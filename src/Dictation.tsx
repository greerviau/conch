import type { ReactNode } from "react";
import { profileSummary } from "./Profiles";
import { shortcutLabel } from "./Setup";
import { Mic, Sliders, Stop } from "./icons";
import { PageHead, Scroll } from "./ui";
import {
  activeProfile,
  folderName,
  type Assistant,
  type Profile,
  type View,
} from "./types";

/** Where the text of a recording goes while Conch cleans it. */
function destination(profile: Profile, assistants: Assistant[]) {
  const local = "Speech and cleanup stay on this device.";
  const assistant = assistants.find((a) => a.id === profile.enhanced);
  if (!assistant) return local;
  if (!assistant.installed)
    return `${assistant.name} is not installed, so Basic cleanup runs. ${local}`;
  const company = assistant.id === "claude" ? "Anthropic" : "OpenAI";
  return `Speech stays on this device. The transcript goes to ${company}.`;
}

export function Dictation({
  view,
  setup,
  canRecord,
  text,
  dirty,
  onText,
  saveEdit,
  command,
  onProfile,
  onContext,
  onEditProfiles,
  returned,
  onSettings,
  onLogs,
}: {
  view: View;
  /** The setup checklist, while a step is open. */
  setup: ReactNode;
  canRecord: boolean;
  /** The result as edited here. */
  text: string;
  /** Whether `text` holds an edit the backend does not have yet. */
  dirty: boolean;
  onText: (text: string) => void;
  /** Sends the edit to the backend and reports whether nothing is left to send. */
  saveEdit: () => Promise<boolean>;
  /** Runs a backend command and reports whether it succeeded. */
  command: (name: string, args?: Record<string, unknown>) => Promise<boolean>;
  onProfile: (id: string) => void;
  /** Saves the repositories of the active profile. */
  onContext: (repositories: string[]) => void;
  onEditProfiles: () => void;
  /** Whether the page opened from Back to Dictation, so Edit profiles takes focus. */
  returned: boolean;
  onSettings: () => void;
  onLogs: () => void;
}) {
  const profile = activeProfile(view.settings);
  const { profiles, repositories } = view.settings;
  const recording = view.phase === "recording";
  const processing = view.phase === "processing";
  const idle = view.phase === "idle";
  const toggle = view.settings.activation === "toggle";
  const repositoryName = (id: string) => {
    const found = repositories.find((r) => r.id === id);
    return found ? folderName(found.root) : id;
  };
  const title = recording ? (
    "Listening"
  ) : processing ? (
    "Preparing your result"
  ) : !canRecord ? (
    "Finish setup to start"
  ) : !view.shortcuts_available ? (
    "Ready to record"
  ) : (
    <>
      {toggle ? "Press" : "Hold"}{" "}
      <kbd>
        {shortcutLabel(view.settings.hotkey, view.platform === "macos")}
      </kbd>{" "}
      in any app
    </>
  );
  const hint = recording
    ? toggle
      ? "Press the shortcut again or click Finish recording."
      : "Release the shortcut or click Finish recording."
    : processing
      ? "Applying mappings and cleanup."
      : canRecord
        ? "Recordings stop after 180 seconds."
        : null;
  const resultHead = (canRecord || view.result) && (
    <div className="card-head result-head">
      <h2>Last dictation</h2>
      <button
        disabled={!view.result}
        onClick={async () => {
          if (await saveEdit()) await command("copy", { raw: false });
        }}
      >
        Copy result
      </button>
    </div>
  );
  return (
    <>
      <PageHead title="Dictation">
        <button className="ghost" onClick={onSettings}>
          <Sliders size={16} />
          Recording settings
        </button>
      </PageHead>
      <section className="recorder" aria-label="Recorder">
        <div>
          <h2>{title}</h2>
          {hint && <p className="note">{hint}</p>}
        </div>
        <div className="actions">
          {!idle && (
            <button className="ghost" onClick={() => void command("cancel")}>
              Cancel
            </button>
          )}
          {idle && view.can_retry && (
            <button className="ghost" onClick={() => void command("retry")}>
              Retry failed recording
            </button>
          )}
          <button
            className={recording ? "stop" : "primary"}
            disabled={processing || !canRecord}
            onClick={async () => {
              if (await saveEdit())
                await command(recording ? "finish" : "start");
            }}
          >
            {recording ? <Stop size={18} /> : <Mic size={18} />}
            {recording ? "Finish recording" : "Start recording"}
          </button>
        </div>
      </section>
      <section className="active-profile" aria-label="Active profile settings">
        {profiles.length > 1 && (
          <select
            aria-label="Active profile"
            value={profile.id}
            disabled={processing}
            onChange={(e) => onProfile(e.target.value)}
          >
            {profiles.map((p) => (
              <option key={p.id} value={p.id}>
                {p.name}
              </option>
            ))}
          </select>
        )}
        <div className="summary">
          <b>{profileSummary(profile, view.models)}</b>
          <p className="note">{destination(profile, view.assistants)}</p>
        </div>
        <button className="link" autoFocus={returned} onClick={onEditProfiles}>
          Edit profiles
        </button>
        {repositories.length > 0 && (
          <div className="chips" role="group" aria-label="Repository context">
            <span className="note">Context</span>
            {repositories.map((r) => {
              const on = profile.repositories.includes(r.id);
              return (
                <label
                  className="chip"
                  key={r.id}
                  title={`Changes here update the ${profile.name} profile.`}
                >
                  <input
                    type="checkbox"
                    checked={on}
                    disabled={!idle}
                    onChange={(e) =>
                      onContext(
                        e.target.checked
                          ? [...profile.repositories, r.id]
                          : profile.repositories.filter((id) => id !== r.id),
                      )
                    }
                  />
                  <span>{folderName(r.root)}</span>
                </label>
              );
            })}
          </div>
        )}
      </section>
      {!setup && resultHead}
      <Scroll>
        {setup}
        {setup && resultHead}
        {resultHead && (
          <section className="last-result" aria-label="Last dictation">
            <textarea
              aria-label="Editable result"
              className="result"
              disabled={!idle}
              value={text}
              onChange={(e) => onText(e.target.value)}
              onBlur={() => void saveEdit()}
              placeholder="Your completed dictation appears here."
            />
            <p className="note">
              {view.result?.status ||
                "The initial result is copied automatically. Eligible focused inputs receive one paste."}{" "}
              Review edits stay here until you copy them.{" "}
              <button className="link" onClick={onLogs}>
                Timing and details in Logs
              </button>
            </p>
            {view.result && (
              <details>
                <summary>Raw transcript and cleanup comparison</summary>
                <div className="card-head">
                  <h3>Raw transcript</h3>
                  <button
                    className="link"
                    onClick={() => void command("copy", { raw: true })}
                  >
                    Copy raw transcript
                  </button>
                </div>
                <pre>{view.result.raw}</pre>
                <h3>Basic result</h3>
                <pre>{view.result.basic}</pre>
                <h3>Current result</h3>
                <pre>{view.result.text}</pre>
              </details>
            )}
          </section>
        )}
        {!!view.result?.edits.length && (
          <section className="review">
            <h2>Accepted edits</h2>
            {view.result.edits.map((e, i) => (
              <div className="candidate" key={i}>
                <span>
                  <code>{e.original}</code> to <code>{e.replacement}</code>
                </span>
                <button
                  disabled={dirty || view.phase !== "idle"}
                  onClick={() => void command("undo", { index: i })}
                >
                  Undo
                </button>
              </div>
            ))}
          </section>
        )}
        {!!view.result?.suggestions.length && (
          <section className="review">
            <h2>Review suggestions</h2>
            {view.result.suggestions.map((s, i) => (
              <article className="suggestion" key={`${i}-${s.original}`}>
                <p>
                  {s.conflict ? "Mapping conflict" : "Repository suggestion"}:{" "}
                  <code>{s.original}</code>
                </p>
                {s.candidates.map((c, j) => (
                  <div className="candidate" key={`${c.repository}-${j}`}>
                    <div>
                      <code>{c.text}</code>
                      <small>
                        {repositoryName(c.repository)} / {c.file}
                      </small>
                    </div>
                    <button
                      disabled={dirty || view.phase !== "idle"}
                      onClick={() =>
                        void command("accept", { index: i, candidate: j })
                      }
                    >
                      Accept
                    </button>
                    {!s.conflict && (
                      <button
                        disabled={dirty || view.phase !== "idle"}
                        onClick={() =>
                          void command("accept_always", {
                            index: i,
                            candidate: j,
                          })
                        }
                      >
                        Accept and always replace
                      </button>
                    )}
                  </div>
                ))}
                <button
                  className="ghost"
                  disabled={dirty || view.phase !== "idle"}
                  onClick={() => void command("reject", { index: i })}
                >
                  Keep original
                </button>
              </article>
            ))}
          </section>
        )}
      </Scroll>
    </>
  );
}

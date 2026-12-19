import { useEffect, useRef, useState } from "react";
import {
  LanguageMenu,
  ModelStatus,
  RECOGNIZER_TRADEOFF,
  RecognizerMenu,
  voiceDetectionNote,
} from "./ModelChoice";
import {
  cleanupModel,
  modelForLanguage,
  recognizerInfo,
  size,
  supports,
  voiceDetection,
} from "./models";
import { Plus } from "./icons";
import { Group, Row, Scroll, Toggle } from "./ui";
import {
  activeProfile,
  folderName,
  type Assistant,
  type AssistantModel,
  type Cleanup,
  type IndexRow,
  type Language,
  type ModelView,
  type Profile,
  type Settings,
} from "./types";

export const ENHANCED_LABELS: Record<string, string> = {
  disabled: "Basic only",
  managed: "Managed S1-mini",
  claude: "Claude Code",
  codex: "Codex",
  local: "Local endpoint",
};

const plural = (n: number, one: string, many: string) =>
  `${n} ${n === 1 ? one : many}`;

/** "Small (English), Basic only, 1 repository" for the profile list. */
export function profileSummary(profile: Profile, models: ModelView[]) {
  return [
    recognizerInfo(models, profile.recognizer).label,
    ENHANCED_LABELS[profile.enhanced] ?? profile.enhanced,
    profile.repositories.length
      ? plural(profile.repositories.length, "repository", "repositories")
      : "No repositories",
  ].join(", ");
}

export function Profiles({
  settings,
  onChange,
  models,
  languages,
  indexes,
  ready,
  downloadingId,
  downloadBusy,
  percent,
  onDownload,
  assistants,
  claudeModels,
}: {
  /** The draft settings; changes wait for Save changes. */
  settings: Settings;
  onChange: (settings: Settings) => void;
  models: ModelView[];
  languages: Language[];
  indexes: IndexRow[];
  /** Whether a model and everything it needs are on disk. */
  ready: (id: string) => boolean;
  downloadingId: string | null;
  downloadBusy: boolean;
  percent: number | null;
  onDownload: (id: string) => void;
  /** The command-line assistants cleanup can use, with whether each is installed. */
  assistants: Assistant[];
  /** The models Claude Code cleanup offers, the default first. */
  claudeModels: AssistantModel[];
}) {
  const [editingId, setEditingId] = useState(settings.active_profile);
  // A profile added here opens with the cursor in its name.
  const [addedId, setAddedId] = useState<string>();
  const profile =
    settings.profiles.find((p) => p.id === editingId) ??
    activeProfile(settings);
  const active = activeProfile(settings).id;
  const list = useRef<HTMLDivElement>(null);
  // An added profile goes below the ones on screen, so the list scrolls to it.
  useEffect(() => {
    list.current
      ?.querySelector("[aria-pressed=true]")
      ?.scrollIntoView?.({ block: "nearest" });
  }, [profile.id]);
  const update = (patch: Partial<Profile>) =>
    onChange({
      ...settings,
      profiles: settings.profiles.map((p) =>
        p.id === profile.id ? { ...p, ...patch } : p,
      ),
    });
  const cleanup = settings.cleanup;
  const updateCleanup = (patch: Partial<Cleanup>) =>
    onChange({ ...settings, cleanup: { ...cleanup, ...patch } });
  const add = (from: Profile, name: string) => {
    const added: Profile = { ...from, id: crypto.randomUUID(), name };
    onChange({ ...settings, profiles: [...settings.profiles, added] });
    setEditingId(added.id);
    setAddedId(added.id);
  };
  const remove = () => {
    const profiles = settings.profiles.filter((p) => p.id !== profile.id);
    onChange({
      ...settings,
      profiles,
      active_profile:
        settings.active_profile === profile.id
          ? profiles[0].id
          : settings.active_profile,
    });
    setEditingId(profile.id === active ? profiles[0].id : active);
  };
  const recognizer = recognizerInfo(models, profile.recognizer);
  const vad = voiceDetection(models);
  const voiceDetectionOnly =
    models.some((m) => m.id === profile.recognizer && m.ready) &&
    !ready(vad.id);
  const mini = cleanupModel(models);
  const managedUnsupported =
    profile.enhanced === "managed" && !supports(mini, profile.language);
  const assistant = assistants.find((a) => a.id === profile.enhanced);
  const languageName =
    profile.language === "auto"
      ? "Auto-detect"
      : (languages.find((l) => l.code === profile.language)?.name ??
        profile.language);
  return (
    <>
      <div className="profile-list">
        <div role="group" aria-label="Profiles" ref={list}>
          {settings.profiles.map((p) => (
            <button
              key={p.id}
              aria-pressed={p.id === profile.id}
              title={`${p.name.trim() || "Unnamed profile"} - ${profileSummary(p, models)}`}
              onClick={() => {
                setEditingId(p.id);
                setAddedId(undefined);
              }}
            >
              <b>{p.name.trim() || "Unnamed profile"}</b>
              {p.id === active && <span className="badge">Active</span>}
              <small>{profileSummary(p, models)}</small>
            </button>
          ))}
        </div>
        <button
          className="link"
          onClick={() =>
            add(
              {
                ...profile,
                enhanced: "disabled",
                repositories: [],
                auto_accept: false,
              },
              "New profile",
            )
          }
        >
          <Plus />
          Add profile
        </button>
      </div>
      <Scroll key={profile.id}>
        <Group title="Recognition">
          <Row title="Profile name">
            <input
              aria-label="Profile name"
              aria-invalid={!profile.name.trim()}
              aria-describedby={!profile.name.trim() ? "name-error" : undefined}
              autoFocus={profile.id === addedId}
              value={profile.name}
              onChange={(e) => update({ name: e.target.value })}
            />
          </Row>
          {!profile.name.trim() && (
            <p className="error" id="name-error">
              Give the profile a name before saving.
            </p>
          )}
          <Row
            title="Language"
            note={
              profile.language === "en" ? undefined : (
                <>
                  {profile.language === "auto" &&
                    "Auto-detect is less reliable for recordings under a few seconds. A recording keeps the language Conch hears first. "}
                  Spelled-letter matching works for English only.
                </>
              )
            }
          >
            <LanguageMenu
              languages={languages}
              models={models}
              value={profile.language}
              disabled={downloadBusy}
              onChange={(code) =>
                update({
                  language: code,
                  recognizer: modelForLanguage(
                    models,
                    code,
                    profile.recognizer,
                  ),
                })
              }
            />
          </Row>
          <Row title="Recognition model" note={RECOGNIZER_TRADEOFF}>
            <RecognizerMenu
              models={models}
              language={profile.language}
              value={profile.recognizer}
              onChange={(id) => update({ recognizer: id })}
              ready={ready}
              disabled={downloadBusy}
            />
          </Row>
          <ModelStatus
            ready={ready(profile.recognizer)}
            downloading={downloadingId === profile.recognizer}
            percent={percent}
            blocked={downloadBusy}
            label={recognizer.label}
            readyText={`${recognizer.label} is installed. Speech stays on this device.`}
            needText={
              voiceDetectionOnly
                ? "Download voice detection to record."
                : "Download this model to record."
            }
            button={
              voiceDetectionOnly
                ? `Download ${vad.label}, ${size(vad)}`
                : `Download ${recognizer.label}, ${size(recognizer)}`
            }
            note={voiceDetectionOnly ? undefined : voiceDetectionNote(models)}
            onDownload={() => onDownload(profile.recognizer)}
          />
        </Group>
        <Group title="Transcript cleanup">
          <Row
            title="Enhanced cleanup"
            note={`Basic cleanup always runs.${
              managedUnsupported
                ? ` Managed S1-mini supports English only. Conch uses Basic cleanup for ${languageName}.`
                : ""
            }`}
          >
            <select
              aria-label="Enhanced cleanup"
              value={profile.enhanced}
              onChange={(e) => update({ enhanced: e.target.value })}
            >
              <option value="disabled">Disabled</option>
              <option value="managed">Managed S1-mini</option>
              <option value="claude">Claude Code</option>
              <option value="codex">Codex</option>
              <option value="local">Local endpoint</option>
            </select>
          </Row>
          {profile.enhanced === "managed" && (
            <ModelStatus
              ready={ready(mini.id)}
              downloading={downloadingId === mini.id}
              percent={percent}
              blocked={downloadBusy}
              label={mini.label}
              readyText={`${mini.label} is installed.`}
              needText="Conch uses Basic cleanup until you install S1-mini."
              button={`Download ${mini.label}, ${size(mini)}`}
              onDownload={() => onDownload(mini.id)}
            />
          )}
          {profile.enhanced === "claude" && (
            <Row
              title="Claude model"
              note="All Claude Code profiles share this model. Haiku uses the least of your plan."
            >
              <select
                aria-label="Claude model"
                value={cleanup.claude_model}
                onChange={(e) =>
                  updateCleanup({ claude_model: e.target.value })
                }
              >
                {claudeModels.map((m) => (
                  <option key={m.id} value={m.id}>
                    {m.label}
                  </option>
                ))}
              </select>
            </Row>
          )}
          {assistant && (
            <div className="callout">
              <p>
                {assistant.installed
                  ? `${assistant.name} is installed.`
                  : `${assistant.name} is not installed. Conch uses Basic cleanup until you install it and sign in.`}
              </p>
              <p>
                Dictated text leaves this device. {assistant.name} sends it to{" "}
                {assistant.id === "claude" ? "Anthropic" : "OpenAI"} with your
                own sign-in, and it counts toward that account's usage.
                Protected spans use placeholders, but the transcript can still
                contain confidential text. Conch sends no audio, source files,
                vocabulary indexes, or clipboard content.
              </p>
              {assistant.id === "codex" && (
                <p>Codex can take 5 to 12 seconds.</p>
              )}
            </div>
          )}
          {profile.enhanced === "local" && (
            <>
              <Row
                title="Endpoint"
                note="All profiles share this local OpenAI-compatible chat-completions endpoint."
              >
                <input
                  aria-label="Endpoint"
                  type="url"
                  autoComplete="off"
                  value={cleanup.endpoint}
                  onChange={(e) => updateCleanup({ endpoint: e.target.value })}
                  placeholder="http://127.0.0.1:8080/v1/chat/completions"
                />
              </Row>
              <Row title="Model">
                <input
                  aria-label="Model"
                  value={cleanup.model}
                  onChange={(e) => updateCleanup({ model: e.target.value })}
                />
              </Row>
            </>
          )}
          {profile.enhanced !== "disabled" && (
            <p className="note">
              Enhanced cleanup can change the meaning. It takes up to 3,000
              bytes and falls back to Basic cleanup on failure.
            </p>
          )}
        </Group>
        <Group title="Repository context">
          {settings.repositories.length === 0 ? (
            <p className="note">
              Add repositories under Vocabulary to use their identifiers here.
            </p>
          ) : (
            <div className="repolist">
              {settings.repositories.map((r) => {
                const terms = indexes.find((x) => x[0] === r.id)?.[1].entries;
                return (
                  <label key={r.id}>
                    <input
                      type="checkbox"
                      checked={profile.repositories.includes(r.id)}
                      onChange={(e) =>
                        update({
                          repositories: e.target.checked
                            ? [...profile.repositories, r.id]
                            : profile.repositories.filter((id) => id !== r.id),
                        })
                      }
                    />
                    <span>{folderName(r.root)}</span>
                    {terms !== undefined && (
                      <span className="rmeta">
                        {terms.toLocaleString("en-US")} terms
                      </span>
                    )}
                  </label>
                );
              })}
            </div>
          )}
          <Row
            title="Auto-accept"
            note={
              profile.auto_accept
                ? "Applies unambiguous matches by sound. Undo them under Accepted edits."
                : "Apply unambiguous repository suggestions before delivery."
            }
          >
            <Toggle
              label="Auto-accept repository suggestions"
              checked={profile.auto_accept}
              onChange={(auto_accept) => update({ auto_accept })}
            />
          </Row>
        </Group>
      </Scroll>
      <div className="actions profile-actions">
        {profile.id !== active && (
          <button
            onClick={() =>
              onChange({ ...settings, active_profile: profile.id })
            }
          >
            Make active
          </button>
        )}
        <button onClick={() => add(profile, `${profile.name} copy`)}>
          Duplicate
        </button>
        <span className="spacer" />
        {settings.profiles.length > 1 && (
          <button className="ghost danger-text" onClick={remove}>
            Delete profile
          </button>
        )}
      </div>
    </>
  );
}

import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Controls, useChoices } from "./ComputerControls";
import { Check, Close, Lock, Plus } from "./icons";
import { Group, PageHead, Row, Scroll, SubPages, Toggle } from "./ui";
import type { Access, Choices, ComputerUse, Needs, View } from "./types";

const TABS = ["Setup", "Controls", "Permissions"] as const;
/** How often the page looks for a permission that is still missing, in milliseconds. */
const RECHECK = 3000;
/** The longest text about the user that Conch keeps. */
const CONTEXT = 4000;
const ACCESS: [Access, string][] = [
  ["free", "Nothing"],
  ["sensitive", "Sending, deleting, paying"],
  ["every", "Every action"],
  ["blocked", "Blocked"],
];
const APPROVAL: [ComputerUse["approval"], string][] = [
  ["click", "Click only"],
  ["phrase", 'Click or "yes, approve it"'],
  ["yes", 'Click or "yes"'],
];

/** One check of a choice at a time, also when the page closes and opens: a slow driver would
 * collect them. */
const reading = new Map<string, Promise<Needs>>();
function readNeeds(key: string, assistant: string, hermes: string) {
  const running = reading.get(key);
  if (running) return running;
  const read = invoke<Needs>("computer_needs", { assistant, hermes }).finally(
    () => reading.delete(key),
  );
  reading.set(key, read);
  return read;
}
const ASSISTANTS = {
  claude: {
    name: "Claude Code",
    sends: "Sends window text and pictures to Anthropic.",
  },
  codex: {
    name: "Codex",
    sends: "Sends window text and pictures to OpenAI.",
  },
  hermes: {
    name: "Hermes",
    sends: "Sends window text and pictures to your Hermes server.",
  },
};

export function ComputerUsePage({
  view,
  draft,
  onChange,
  command,
  onCapture,
}: {
  view: View;
  /** The draft settings; changes wait for Save changes. */
  draft: ComputerUse;
  onChange: (patch: Partial<ComputerUse>) => void;
  /** Runs a backend command and reports whether it succeeded. */
  command: (name: string, args?: Record<string, unknown>) => Promise<boolean>;
  /** Pauses the shortcuts while the user presses a new one. */
  onCapture: (active: boolean) => Promise<void>;
}) {
  const [tab, setTab] = useState<(typeof TABS)[number]>("Setup");
  const [needs, setNeeds] = useState<Needs>();
  const [busy, setBusy] = useState(false);
  const [choices, readChoices] = useChoices();
  const { enabled, shortcut } = view.settings.computer_use;
  const { assistant, hermes } = draft;
  // Conch checks an address only once it is saved.
  const address = view.settings.computer_use.hermes;
  // It is turned on with the saved assistant, so a new choice is saved first.
  const unsaved =
    assistant !== view.settings.computer_use.assistant || hermes !== address;
  const ready =
    !!needs &&
    needs.driver &&
    needs.accessibility &&
    needs.screen &&
    needs.assistant &&
    !unsaved;
  const [unknown, setUnknown] = useState(false);
  // The choice that the latest check is about. The answer for an older one does not count.
  const latest = useRef("");
  const check = useCallback(() => {
    const key = `${assistant} ${hermes} ${address}`;
    latest.current = key;
    return readNeeds(key, assistant, hermes).then(
      (needs) => {
        if (latest.current !== key) return;
        setNeeds(needs);
        setUnknown(false);
      },
      () => {
        if (latest.current === key) setUnknown(true);
      },
    );
  }, [assistant, hermes, address]);
  useEffect(() => {
    // Each letter of an address would start a check.
    const timer = window.setTimeout(
      () => void check(),
      latest.current ? 400 : 0,
    );
    return () => window.clearTimeout(timer);
  }, [check]);
  useEffect(() => {
    const focused = () => void check();
    window.addEventListener("focus", focused);
    return () => window.removeEventListener("focus", focused);
  }, [check]);
  // System Settings tells nobody when a switch there changes.
  const [soundAsked, setSoundAsked] = useState(false);
  const waiting =
    (!!needs?.driver && !(needs.accessibility && needs.screen)) ||
    (soundAsked && needs?.sound !== "allowed");
  useEffect(() => {
    if (!waiting) return;
    const timer = window.setInterval(() => void check(), RECHECK);
    return () => window.clearInterval(timer);
  }, [waiting, check]);
  const askSound = () => {
    setSoundAsked(true);
    void command("computer_sound");
  };
  const enable = async (enabled: boolean) => {
    setBusy(true);
    await command("computer_enable", { enabled });
    await check();
    setBusy(false);
  };
  return (
    <>
      <PageHead title="Computer use">
        <div className="actions">
          {enabled && (
            <button
              className="primary"
              onClick={() => void command("computer_open")}
            >
              Open widget
            </button>
          )}
          <Toggle
            label="Computer use"
            checked={enabled}
            disabled={busy || (!enabled && !ready)}
            onChange={(on) => void enable(on)}
          />
        </div>
      </PageHead>
      <SubPages
        label="Computer use pages"
        names={TABS}
        value={tab}
        onChange={setTab}
      />
      <Scroll key={tab}>
        {tab === "Setup" && (
          <Setup
            view={view}
            draft={draft}
            choices={choices}
            unsaved={unsaved}
            onChange={onChange}
            needs={needs}
            unknown={unknown}
            check={check}
            command={command}
            enabled={enabled}
            ready={ready}
            busy={busy}
            onSound={askSound}
            onEnable={() => void enable(true)}
          />
        )}
        {tab === "Controls" && (
          <Controls
            shortcut={shortcut}
            draft={draft}
            choices={choices}
            onChoices={readChoices}
            onChange={onChange}
            command={command}
            onCapture={onCapture}
            echoes={needs?.sound === "denied" || needs?.sound === "unasked"}
            onSound={askSound}
          />
        )}
        {tab === "Permissions" && (
          <Permissions
            draft={draft}
            installed={choices?.apps ?? []}
            onChange={onChange}
          />
        )}
      </Scroll>
    </>
  );
}

const Done = ({ children }: { children: string }) => (
  <span className="tag ok with-icon">
    <Check size={14} />
    {children}
  </span>
);

function Setup({
  view,
  draft,
  choices,
  unsaved,
  onChange,
  needs,
  unknown,
  check,
  command,
  enabled,
  ready,
  busy,
  onSound,
  onEnable,
}: {
  view: View;
  draft: ComputerUse;
  choices?: Choices;
  /** Whether another assistant was chosen and not saved yet. */
  unsaved: boolean;
  onChange: (patch: Partial<ComputerUse>) => void;
  needs?: Needs;
  /** Whether the last check failed. */
  unknown: boolean;
  check: () => Promise<void>;
  command: (name: string, args?: Record<string, unknown>) => Promise<boolean>;
  enabled: boolean;
  ready: boolean;
  busy: boolean;
  /** Asks for access to what the Mac plays. */
  onSound: () => void;
  onEnable: () => void;
}) {
  const [percent, setPercent] = useState<number>();
  useEffect(() => {
    const heard = listen<[number, number]>("driver-progress", (e) =>
      setPercent(Math.round((e.payload[0] / e.payload[1]) * 100)),
    );
    return () => void heard.then((stop) => stop());
  }, []);
  const models = {
    claude: { field: "model", offered: view.claude_models },
    codex: { field: "codex_model", offered: choices?.codex_models ?? [] },
    hermes: undefined,
  }[draft.assistant] as
    | { field: "model" | "codex_model"; offered: Choices["codex_models"] }
    | undefined;
  const install = async () => {
    setPercent(0);
    await command("computer_driver");
    await check();
    setPercent(undefined);
  };
  const access = (allowed: boolean | undefined, name: string) =>
    allowed ? (
      <Done>Allowed</Done>
    ) : (
      <button
        disabled={!needs?.driver}
        aria-label={`Allow ${name}`}
        onClick={() => void command("computer_grant")}
      >
        Allow
      </button>
    );
  return (
    <>
      {unknown && (
        <p className="actions" role="alert">
          <span className="error">Conch could not check what is missing.</span>
          <button onClick={() => void check()}>Check again</button>
        </p>
      )}
      <Group title="Connection">
        <Row title="Assistant" note={ASSISTANTS[draft.assistant].sends}>
          {needs?.assistant && <Done>Ready</Done>}
          <select
            aria-label="Assistant"
            value={draft.assistant}
            onChange={(e) =>
              onChange({
                assistant: e.target.value as ComputerUse["assistant"],
              })
            }
          >
            {Object.entries(ASSISTANTS).map(([id, { name }]) => (
              <option key={id} value={id}>
                {name}
              </option>
            ))}
          </select>
        </Row>
        {draft.assistant === "hermes" && (
          <Row
            title="Server address"
            note="Set HERMES_API_KEY in your shell profile. Conch cannot check what Hermes does on its own server."
          >
            <input
              type="url"
              autoComplete="off"
              aria-label="Hermes address"
              spellCheck={false}
              value={draft.hermes}
              onChange={(e) => onChange({ hermes: e.target.value })}
            />
          </Row>
        )}
        {models && (
          <Row title="Model">
            <select
              aria-label="Computer use model"
              value={draft[models.field]}
              onChange={(e) => onChange({ [models.field]: e.target.value })}
            >
              {models.offered.map((model) => (
                <option key={model.id} value={model.id}>
                  {model.label}
                </option>
              ))}
            </select>
          </Row>
        )}
        {!needs?.assistant && (
          <Row title={ASSISTANTS[draft.assistant].name} note={needs?.problem}>
            <button disabled={!needs} onClick={() => void check()}>
              Check again
            </button>
          </Row>
        )}
      </Group>
      <Group title="Mac access">
        <Row
          title="Cua Driver"
          note={
            percent === undefined
              ? "The separate app that reads windows and clicks for Conch."
              : percent < 100
                ? `Downloading, ${percent}%`
                : "Checking and installing"
          }
        >
          {needs?.driver ? (
            <Done>Installed</Done>
          ) : (
            <button
              disabled={!needs || percent !== undefined}
              onClick={() => void install()}
            >
              Download, 73 MB
            </button>
          )}
        </Row>
        <Row title="Accessibility">
          {access(needs?.accessibility, "Accessibility")}
        </Row>
        <Row title="Screen Recording">
          {access(needs?.screen, "Screen Recording")}
        </Row>
        {needs && needs.sound !== "unknown" && (
          <Row
            title="System audio"
            note="Optional. Conch hears you over a video when the mic stays open. It listens only while something plays and keeps nothing."
          >
            {needs.sound === "allowed" ? (
              <Done>Allowed</Done>
            ) : (
              <button aria-label="Allow System audio" onClick={onSound}>
                Allow
              </button>
            )}
          </Row>
        )}
      </Group>
      {!enabled && (
        <div className="actions setup-end">
          <button
            className="primary"
            disabled={!ready || busy}
            onClick={onEnable}
          >
            Turn on computer use
          </button>
          {unsaved && <p className="note">Save your changes first.</p>}
        </div>
      )}
      <div className="group">
        <h2>
          <label htmlFor="context">Your context</label>
        </h2>
        <p className="note" id="context-note">
          Sent to the assistant with every request.
        </p>
        <textarea
          className="context"
          id="context"
          aria-describedby="context-note"
          placeholder="I read mail in Gmail in Brave."
          maxLength={CONTEXT}
          value={draft.context}
          onChange={(e) => onChange({ context: e.target.value })}
        />
      </div>
    </>
  );
}

function AccessChoice({
  label,
  value,
  free = false,
  onChange,
}: {
  label: string;
  value: Access;
  /** Whether Conch may also ask about nothing. */
  free?: boolean;
  onChange: (access: Access) => void;
}) {
  return (
    <select
      aria-label={label}
      value={value}
      onChange={(e) => onChange(e.target.value as Access)}
    >
      {ACCESS.filter(([id]) => free || id !== "free").map(([id, name]) => (
        <option key={id} value={id}>
          {name}
        </option>
      ))}
    </select>
  );
}

function Permissions({
  draft,
  installed,
  onChange,
}: {
  draft: ComputerUse;
  /** The installed apps, by name. */
  installed: string[];
  onChange: (patch: Partial<ComputerUse>) => void;
}) {
  const [name, setName] = useState("");
  const { access, careful, apps } = draft;
  const taken = (name: string) =>
    apps.some((rule) => rule.name.toLowerCase() === name.trim().toLowerCase());
  return (
    <>
      <Group title="Approvals">
        <Row
          title="Approve with"
          note={
            draft.approval === "click"
              ? undefined
              : "The mic turns on when Conch asks. Anyone it hears can approve."
          }
        >
          <select
            aria-label="Approve with"
            value={draft.approval}
            onChange={(e) =>
              onChange({
                approval: e.target.value as ComputerUse["approval"],
              })
            }
          >
            {APPROVAL.map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
        </Row>
      </Group>
      <Group title="Ask before">
        <Row title="Any app">
          <AccessChoice
            label="Default app access"
            value={access}
            onChange={(access) => onChange({ access })}
          />
        </Row>
        <Row title="Terminals, code editors, and System Settings">
          <AccessChoice
            label="Terminal and editor access"
            value={careful}
            onChange={(careful) => onChange({ careful })}
          />
        </Row>
        {apps.map((rule, i) => (
          <Row
            key={rule.name}
            title={rule.name}
            note={
              rule.access === "free"
                ? "Sends, deletes, and pays without asking."
                : undefined
            }
          >
            <AccessChoice
              label={`${rule.name} access`}
              value={rule.access}
              free
              onChange={(access) =>
                onChange({
                  apps: apps.map((other, j) =>
                    j === i ? { ...other, access } : other,
                  ),
                })
              }
            />
            <button
              className="icon"
              aria-label={`Remove the rule for ${rule.name}`}
              title="Remove"
              onClick={() => onChange({ apps: apps.filter((_, j) => j !== i) })}
            >
              <Close />
            </button>
          </Row>
        ))}
        <form
          className="manual"
          onSubmit={(e) => {
            e.preventDefault();
            onChange({
              apps: [...apps, { name: name.trim(), access: "every" }],
            });
            setName("");
          }}
        >
          <input
            aria-label="App name"
            placeholder="App name"
            autoComplete="off"
            list="installed-apps"
            value={name}
            onChange={(e) => setName(e.target.value)}
          />
          <datalist id="installed-apps">
            {installed
              .filter((app) => !taken(app))
              .map((app) => (
                <option key={app} value={app} />
              ))}
          </datalist>
          <button disabled={!name.trim() || taken(name)}>
            <Plus />
            Add app
          </button>
        </form>
        <Row title="Password managers and Conch">
          <span className="with-icon note">
            <Lock />
            Blocked
          </span>
        </Row>
      </Group>
    </>
  );
}

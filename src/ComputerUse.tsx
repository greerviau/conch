import { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Controls, useChoices } from "./ComputerControls";
import { EMPTY, WidgetView } from "./Widget";
import { Check, Close, Lock, Plus } from "./icons";
import { PageHead, Row, Scroll, SubPages, Toggle } from "./ui";
import type { Access, Board, Choices, ComputerUse, Needs, View } from "./types";

const TABS = ["Setup", "Controls", "Permissions"] as const;
/** How often the page looks for a permission that is still missing, in milliseconds. */
const RECHECK = 3000;
/** The longest text about the user that Conch keeps. */
const CONTEXT = 4000;
const ACCESS: [Access, string][] = [
  ["sensitive", "Sensitive actions"],
  ["every", "Every action"],
  ["blocked", "Blocked"],
];

const mail = { app: "Mail", window: "Saturday sail" };
const SAMPLES: [string, Board][] = [
  ["Ready", EMPTY],
  [
    "Working",
    {
      ...EMPTY,
      state: "working",
      app: "Mail",
      steps: [
        { text: "Open Mail", state: "done" },
        { text: "Press Reply", state: "done" },
        { text: 'Type "7:30 works. See you there."', state: "running" },
      ],
    },
  ],
  [
    "Asking",
    {
      ...EMPTY,
      state: "working",
      app: "Mail",
      question: {
        number: 1,
        step: "Press Send",
        reason: "send",
        ...mail,
        fields: [
          "To: robin@example.test",
          "Message: 7:30 works. See you there.",
        ],
        partial: false,
      },
    },
  ],
  [
    "Answer",
    { ...EMPTY, state: "done", reply: "Robin asked to meet at 7:30." },
  ],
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
    sends:
      "Sends your request, window text, and sometimes a picture of the window to Anthropic, under your account.",
  },
  codex: {
    name: "Codex",
    sends:
      "Sends your request, window text, and sometimes a picture of the window to OpenAI, under your account.",
  },
  hermes: {
    name: "Hermes",
    sends:
      "Sends your request, window text, and sometimes a picture of the window to your Hermes server. If Hermes uses a local model, they go no further.",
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
  const waiting = !!needs?.driver && !(needs.accessibility && needs.screen);
  useEffect(() => {
    if (!waiting) return;
    const timer = window.setInterval(() => void check(), RECHECK);
    return () => window.clearInterval(timer);
  }, [waiting, check]);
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
      <div className="computer">
        <div className="computer-settings">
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
              />
            )}
            {tab === "Permissions" && (
              <Permissions draft={draft} onChange={onChange} />
            )}
          </Scroll>
        </div>
        <Sample />
      </div>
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
      <p className="intro">
        Ask Conch to work in your apps. It asks you before it sends, deletes, or
        pays.
      </p>
      {unknown && (
        <p className="actions" role="alert">
          <span className="error">Conch could not check what is missing.</span>
          <button onClick={() => void check()}>Check again</button>
        </p>
      )}
      <h2>Assistant</h2>
      <div className="rows">
        <Row title="Who does the work" note={ASSISTANTS[draft.assistant].sends}>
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
            note="Conch reads the key from HERMES_API_KEY in your shell profile and never saves it. What Hermes does on its own server, such as controlling your home, does not pass the checks of Conch. Hermes asks for those itself."
          >
            <input
              type="text"
              aria-label="Hermes address"
              spellCheck={false}
              value={draft.hermes}
              onChange={(e) => onChange({ hermes: e.target.value })}
            />
          </Row>
        )}
        {models && (
          <Row title="Model" note="A larger model makes fewer mistakes.">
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
        <Row
          title={ASSISTANTS[draft.assistant].name}
          note={needs && !needs.assistant ? needs.problem : undefined}
        >
          {needs?.assistant ? (
            <Done>Ready</Done>
          ) : (
            <button disabled={!needs} onClick={() => void check()}>
              Check again
            </button>
          )}
        </Row>
      </div>
      <h2>Your context</h2>
      <p className="note">
        Tell the assistant about yourself and how you work. It gets this with
        every request.
      </p>
      <textarea
        aria-label="Your context"
        placeholder="I read mail in Gmail in Brave. My calendar is Google Calendar. Sam is my sister."
        maxLength={CONTEXT}
        value={draft.context}
        onChange={(e) => onChange({ context: e.target.value })}
      />
      <h2>Mac access</h2>
      <div className="rows">
        <Row
          title="Cua Driver"
          note={
            percent === undefined
              ? "The free app that reads windows and clicks for Conch. It has its own permissions."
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
        <Row title="Accessibility" note="Lets Cua Driver click and type.">
          {access(needs?.accessibility, "Accessibility")}
        </Row>
        <Row
          title="Screen Recording"
          note="Lets Cua Driver see the windows of your apps."
        >
          {access(needs?.screen, "Screen Recording")}
        </Row>
      </div>
      {!enabled && (
        <>
          <p className="actions setup-end">
            <button
              className="primary"
              disabled={!ready || busy}
              onClick={onEnable}
            >
              Turn on computer use
            </button>
          </p>
          <p className="note">
            {unsaved
              ? "Save your changes before you turn computer use on."
              : "Computer use is off. Nothing reads your windows until you turn it on and send a request."}
          </p>
        </>
      )}
    </>
  );
}

function Permissions({
  draft,
  onChange,
}: {
  draft: ComputerUse;
  onChange: (patch: Partial<ComputerUse>) => void;
}) {
  const [name, setName] = useState("");
  const { access, apps } = draft;
  const order = ACCESS.map(([id]) => id);
  const taken = apps.some(
    (rule) => rule.name.toLowerCase() === name.trim().toLowerCase(),
  );
  const locked = (label: string) => (
    <span className="with-icon note">
      <Lock />
      {label}
    </span>
  );
  return (
    <>
      <h2>Always ask first</h2>
      <p className="note">
        Conch asks before it sends, deletes, or pays, and before it opens a web
        address that could carry what it read to a site you do not know. If the
        window changes before you answer, it asks again.
      </p>
      <div className="rows">
        <Row
          title="Password managers"
          note="Conch never reads them, and never types in a password field."
        >
          {locked("Blocked")}
        </Row>
        <Row
          title="Terminal, editors, and System Settings"
          note="They can run commands or change your Mac."
        >
          {locked("Every action")}
        </Row>
      </div>
      <h2>Other apps</h2>
      <div className="rows">
        <Row title="Ask before">
          <select
            aria-label="Default app access"
            value={access}
            onChange={(e) => onChange({ access: e.target.value as Access })}
          >
            {ACCESS.map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
        </Row>
        {apps.map((rule, i) => (
          <Row key={rule.name} title={rule.name}>
            <select
              aria-label={`${rule.name} access`}
              value={rule.access}
              onChange={(e) =>
                onChange({
                  apps: apps.map((other, j) =>
                    j === i
                      ? { ...other, access: e.target.value as Access }
                      : other,
                  ),
                })
              }
            >
              {ACCESS.filter(
                ([id]) =>
                  id === rule.access ||
                  (id !== "sensitive" &&
                    order.indexOf(id) >= order.indexOf(access)),
              ).map(([id, label]) => (
                <option key={id} value={id}>
                  {label}
                </option>
              ))}
            </select>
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
      </div>
      <form
        className="manual"
        onSubmit={(e) => {
          e.preventDefault();
          onChange({
            apps: [...apps, { name: name.trim(), access: "blocked" }],
          });
          setName("");
        }}
      >
        <input
          aria-label="App name"
          placeholder="App name, such as Messages"
          value={name}
          onChange={(e) => setName(e.target.value)}
        />
        <button disabled={!name.trim() || taken}>
          <Plus />
          Restrict app
        </button>
      </form>
      <p className="note">A rule can only make access stricter.</p>
    </>
  );
}

/** Shows what the widget looks like, with made-up requests and no effect. */
function Sample() {
  const [name, setName] = useState(SAMPLES[1][0]);
  const board = SAMPLES.find(([sample]) => sample === name)![1];
  return (
    <section className="sample" aria-label="Widget preview">
      <h2>Widget preview</h2>
      <div className="stage" inert>
        <WidgetView board={board} />
      </div>
      <div className="segmented" role="group" aria-label="Preview">
        {SAMPLES.map(([sample]) => (
          <button
            key={sample}
            className={sample === name ? "on" : ""}
            aria-pressed={sample === name}
            onClick={() => setName(sample)}
          >
            {sample}
          </button>
        ))}
      </div>
      <p className="note">A sample. No apps are connected.</p>
    </section>
  );
}

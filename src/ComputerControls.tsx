import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ShortcutRecorder } from "./Setup";
import { Check, Close, Plus } from "./icons";
import { Group, Row, Toggle } from "./ui";
import type { Choices, ComputerUse, Position, WakeModel } from "./types";

const EARLY: [ComputerUse["early"], string, string?][] = [
  ["nothing", "Wait"],
  [
    "prepare",
    "Get ready",
    "Opens the app you name. The rest waits until you finish.",
  ],
  [
    "act",
    "Start working",
    "Opens and finds things as you talk. Uses more of your assistant's limits.",
  ],
];
const POSITIONS: [Position, string][] = [
  ["top-left", "Top left"],
  ["top", "Top center"],
  ["top-right", "Top right"],
  ["left", "Left center"],
  ["center", "Center"],
  ["right", "Right center"],
  ["bottom-left", "Bottom left"],
  ["bottom", "Bottom center"],
  ["bottom-right", "Bottom right"],
];
const WAKE_BY: [ComputerUse["wake_by"], string][] = [
  ["phrase", "Typed phrase"],
  ["file", "openWakeWord file"],
];
const SENSITIVITY: [ComputerUse["sensitivity"], string][] = [
  ["low", "Low"],
  ["balanced", "Balanced"],
  ["high", "High"],
];
const ANSWERS: [ComputerUse["answers"], string][] = [
  ["screen", "On the screen"],
  ["widget", "In the widget"],
];
const ANSWER_SIZES: [ComputerUse["answer_size"], string][] = [
  ["small", "Small"],
  ["medium", "Medium"],
  ["large", "Large"],
];
const SIZES: [ComputerUse["size"], string][] = [
  ["small", "Small"],
  ["full", "Full"],
];
const QUALITY: [ComputerUse["quality"], string][] = [
  ["fast", "Fast"],
  ["balanced", "Balanced"],
  ["best", "Best"],
];
/** How long an answer stays, in seconds. */
const LINGER: [string, string][] = [
  ["15", "After 15 seconds"],
  ["30", "After 30 seconds"],
  ["60", "After 1 minute"],
  ["300", "After 5 minutes"],
  ["0", "Never"],
];
/** The longest wake word, and the most of them, that Conch keeps. */
const LONGEST = 40;
const MOST = 8;
/** The longest thing to remember, and the most of them. */
const MEMORY = 200;
const MEMORIES = 50;

function Select<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: readonly (readonly [T, string, string?])[];
  onChange: (value: T) => void;
}) {
  return (
    <select
      aria-label={label}
      value={value}
      onChange={(e) => onChange(e.target.value as T)}
    >
      {options.map(([id, name]) => (
        <option key={id} value={id}>
          {name}
        </option>
      ))}
    </select>
  );
}

/** Two choices or a few more side by side. */
function Segmented<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: readonly (readonly [T, string])[];
  onChange: (value: T) => void;
}) {
  return (
    <div className="segmented" role="group" aria-label={label}>
      {options.map(([id, name]) => (
        <button
          key={id}
          className={id === value ? "on" : ""}
          aria-pressed={id === value}
          onClick={() => onChange(id)}
        >
          {name}
        </button>
      ))}
    </div>
  );
}

/** What the settings offer, read once and again after a download. */
export function useChoices() {
  const [choices, setChoices] = useState<Choices>();
  const read = useCallback(
    () => invoke<Choices>("computer_choices").then(setChoices, () => undefined),
    [],
  );
  useEffect(() => void read(), [read]);
  return [choices, read] as const;
}

export function Controls({
  shortcut,
  draft,
  choices,
  onChoices,
  onChange,
  command,
  onCapture,
  echoes,
  onSound,
}: {
  /** The shortcut in use, which changes at once. */
  shortcut: string;
  draft: ComputerUse;
  choices?: Choices;
  /** Reads the choices again. */
  onChoices: () => Promise<void>;
  onChange: (patch: Partial<ComputerUse>) => void;
  command: (name: string, args?: Record<string, unknown>) => Promise<boolean>;
  onCapture: (active: boolean) => Promise<void>;
  /** Whether Conch still needs access to take what the Mac plays out of the microphone. */
  echoes: boolean;
  /** Asks for that access. */
  onSound: () => void;
}) {
  const early =
    draft.assistant === "hermes" && draft.early === "act"
      ? "Hermes waits for the whole request. Until then, Conch only gets ready."
      : EARLY.find(([id]) => id === draft.early)?.[2];
  return (
    <>
      <Group title="Listening">
        <Row title="Widget shortcut">
          <ShortcutRecorder
            value={shortcut}
            mac
            onCapture={onCapture}
            onChange={(shortcut) =>
              void command("computer_shortcut", { shortcut })
            }
          />
        </Row>
        <Row
          title="Keep mic open"
          note="Stays on after a request until you stop it or close the widget."
        >
          <Toggle
            label="Keep mic open"
            checked={draft.keep_open}
            onChange={(keep_open) => onChange({ keep_open })}
          />
        </Row>
        {echoes && (draft.keep_open || draft.wake) && (
          <Row
            title="System audio"
            note="While its mic is on, Conch also hears what your Mac plays and can take it for your words. With this access, it leaves that out."
          >
            <button aria-label="Allow System audio" onClick={onSound}>
              Allow
            </button>
          </Row>
        )}
        <Row title="While you speak" note={early}>
          <Select
            label="While you speak"
            value={draft.early}
            options={EARLY}
            onChange={(early) => onChange({ early })}
          />
        </Row>
        <Judge draft={draft} onChange={onChange} />
      </Group>
      <WakeWords draft={draft} onChange={onChange} />
      <Group title="Answers">
        <Row title="Show answers">
          <Segmented
            label="Show answers"
            value={draft.answers}
            options={ANSWERS}
            onChange={(answers) => onChange({ answers })}
          />
        </Row>
        {draft.answers === "screen" && (
          <Row title="Answer size">
            <Segmented
              label="Answer size"
              value={draft.answer_size}
              options={ANSWER_SIZES}
              onChange={(answer_size) => onChange({ answer_size })}
            />
          </Row>
        )}
        <Row title="Draw on the screen">
          <Toggle
            label="Draw on the screen"
            checked={draft.draw}
            onChange={(draw) => onChange({ draw })}
          />
        </Row>
        <Row title="Speak answers">
          <Toggle
            label="Speak answers"
            checked={draft.speak}
            onChange={(speak) => onChange({ speak })}
          />
        </Row>
        {draft.speak && choices && (
          <Voice
            draft={draft}
            choices={choices}
            onChoices={onChoices}
            onChange={onChange}
            command={command}
          />
        )}
      </Group>
      <Group title="Widget">
        <Row title="Size">
          <Segmented
            label="Size"
            value={draft.size}
            options={SIZES}
            onChange={(size) => onChange({ size })}
          />
        </Row>
        <Row title="Hide in full screen">
          <Toggle
            label="Hide in full screen"
            checked={draft.tuck}
            onChange={(tuck) => onChange({ tuck })}
          />
        </Row>
        <Row title="Position">
          <Places
            value={draft.position}
            onChange={(position) => onChange({ position })}
          />
        </Row>
        <Row title="Clear answers">
          <Select
            label="Clear answers"
            value={String(draft.linger)}
            options={LINGER}
            onChange={(linger) => onChange({ linger: Number(linger) })}
          />
        </Row>
      </Group>
      <Group title="Actions">
        <Row
          title="Quick actions"
          note="Waits for the app only before Conch looks again, not after every click."
        >
          <Toggle
            label="Quick actions"
            checked={draft.quick}
            onChange={(quick) => onChange({ quick })}
          />
        </Row>
      </Group>
      <Memory draft={draft} onChange={onChange} />
    </>
  );
}

/** A small screen with the places where the widget can open. */
function Places({
  value,
  onChange,
}: {
  value: Position;
  onChange: (position: Position) => void;
}) {
  return (
    <div className="places" role="radiogroup" aria-label="Position">
      {POSITIONS.map(([id, name]) => (
        <input
          key={id}
          type="radio"
          name="position"
          aria-label={name}
          title={name}
          checked={id === value}
          onChange={() => onChange(id)}
        />
      ))}
    </div>
  );
}

function Judge({
  draft,
  onChange,
}: {
  draft: ComputerUse;
  onChange: (patch: Partial<ComputerUse>) => void;
}) {
  const [problem, setProblem] = useState<string | null>(null);
  useEffect(() => {
    if (!draft.judge) return;
    let current = true;
    invoke<string | null>("computer_judge").then(
      (problem) => current && setProblem(problem ?? null),
      (error) => current && setProblem(String(error)),
    );
    return () => {
      current = false;
    };
  }, [draft.judge]);
  return (
    <Row
      title="Judge speech with Jev"
      note={
        <>
          Sends what the mic hears to TypeSafe to decide which words are for
          Conch. Set JEV_API_KEY in your shell profile.
          {draft.judge && problem && (
            <span className="error" role="alert">
              {" "}
              {problem}.
            </span>
          )}
        </>
      }
    >
      <Toggle
        label="Judge speech with Jev"
        checked={draft.judge}
        onChange={(judge) => {
          setProblem(null);
          onChange({ judge });
        }}
      />
    </Row>
  );
}

/** What the user asked Conch to remember. */
function Memory({
  draft: { remember, memories },
  onChange,
}: {
  draft: ComputerUse;
  onChange: (patch: Partial<ComputerUse>) => void;
}) {
  const [text, setText] = useState("");
  const wanted = text.trim().split(/\s+/).join(" ");
  const taken = memories.some(
    (memory) => memory.toLowerCase() === wanted.toLowerCase(),
  );
  return (
    <Group title="Memory">
      <Row
        title="Remember things"
        note="Kept on this Mac. Sent to the assistant with every request."
      >
        <Toggle
          label="Remember things"
          checked={remember}
          onChange={(remember) => onChange({ remember })}
        />
      </Row>
      {remember && (
        <>
          {memories.map((memory) => (
            <Row key={memory} title={memory}>
              <button
                className="icon"
                aria-label={`Remove ${memory}`}
                title="Remove"
                onClick={() =>
                  onChange({
                    memories: memories.filter((other) => other !== memory),
                  })
                }
              >
                <Close />
              </button>
            </Row>
          ))}
          <form
            className="manual"
            onSubmit={(e) => {
              e.preventDefault();
              onChange({ memories: [...memories, wanted] });
              setText("");
            }}
          >
            <input
              aria-label="Something to remember"
              autoComplete="off"
              placeholder='Or say "remember that..."'
              maxLength={MEMORY}
              value={text}
              onChange={(e) => setText(e.target.value)}
            />
            <button disabled={!wanted || taken || memories.length >= MEMORIES}>
              <Plus />
              Add
            </button>
          </form>
        </>
      )}
    </Group>
  );
}

function WakeWords({
  draft,
  onChange,
}: {
  draft: ComputerUse;
  onChange: (patch: Partial<ComputerUse>) => void;
}) {
  const [text, setText] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState("");
  const { wake_words: words, wake_models: models } = draft;
  const files = draft.wake_by === "file";
  const wanted = text.trim().split(/\s+/).join(" ");
  const taken = words.some(
    (word) => word.toLowerCase() === wanted.toLowerCase(),
  );
  const add = async () => {
    setBusy(true);
    setProblem("");
    try {
      const model = await invoke<WakeModel | null>("computer_wake_model");
      if (model) onChange({ wake_models: [...models, model] });
    } catch (error) {
      setProblem(String(error));
    }
    setBusy(false);
  };
  const remove = (name: string, patch: Partial<ComputerUse>, last = false) => (
    <button
      className="icon"
      aria-label={`Remove ${name}`}
      title="Remove"
      disabled={last}
      onClick={() => onChange(patch)}
    >
      <Close />
    </button>
  );
  return (
    <Group title="Wake words">
      <Row
        title="Listen for a wake word"
        note="The mic stays on. What it hears before a wake word never leaves this Mac."
      >
        <Toggle
          label="Listen for a wake word"
          checked={draft.wake}
          onChange={(wake) => onChange({ wake })}
        />
      </Row>
      <Row
        title="Wake with"
        note={
          files && draft.wake && models.length === 0
            ? "Add a file to use a wake word."
            : undefined
        }
      >
        <Select
          label="Wake with"
          value={draft.wake_by}
          options={WAKE_BY}
          onChange={(wake_by) => {
            setProblem("");
            onChange({ wake_by });
          }}
        />
      </Row>
      {files ? (
        <>
          {models.map((model) => (
            <Row key={model.file} title={model.name}>
              {remove(model.name, {
                wake_models: models.filter((other) => other !== model),
              })}
            </Row>
          ))}
          <div className="manual wake-word">
            <button
              disabled={busy || models.length >= MOST}
              onClick={() => void add()}
            >
              <Plus />
              {busy ? "Adding" : "Add .onnx file"}
            </button>
            {problem && (
              <p className="error" role="alert">
                {problem}
              </p>
            )}
          </div>
        </>
      ) : (
        <>
          {words.map((word) => (
            <Row key={word} title={word}>
              {remove(
                word,
                { wake_words: words.filter((other) => other !== word) },
                words.length === 1,
              )}
            </Row>
          ))}
          <form
            className="manual wake-word"
            onSubmit={(e) => {
              e.preventDefault();
              onChange({ wake_words: [...words, wanted] });
              setText("");
            }}
          >
            <input
              aria-label="Wake word"
              autoComplete="off"
              placeholder="New wake word"
              maxLength={LONGEST}
              value={text}
              onChange={(e) => setText(e.target.value)}
            />
            <button
              disabled={
                !/[\p{L}\p{N}]/u.test(wanted) || taken || words.length >= MOST
              }
            >
              <Plus />
              Add wake word
            </button>
          </form>
        </>
      )}
      <Row title="Sensitivity">
        <Select
          label="Sensitivity"
          value={draft.sensitivity}
          options={SENSITIVITY}
          onChange={(sensitivity) => onChange({ sensitivity })}
        />
      </Row>
    </Group>
  );
}

function Voice({
  draft,
  choices,
  onChoices,
  onChange,
  command,
}: {
  draft: ComputerUse;
  choices: Choices;
  onChoices: () => Promise<void>;
  onChange: (patch: Partial<ComputerUse>) => void;
  command: (name: string, args?: Record<string, unknown>) => Promise<boolean>;
}) {
  const [percent, setPercent] = useState<number>();
  useEffect(() => {
    const heard = listen<[number, number]>("speech-progress", (e) =>
      setPercent(Math.floor((e.payload[0] / e.payload[1]) * 100)),
    );
    return () => void heard.then((stop) => stop());
  }, []);
  const system = draft.voice === "system";
  const size = Math.round(choices.speech_size / 1e6);
  return (
    <>
      <Row
        title="Voice"
        note={
          choices.speech || system
            ? undefined
            : "Uses the macOS voice until the download is done."
        }
      >
        <select
          aria-label="Voice"
          value={draft.voice}
          onChange={(e) => onChange({ voice: e.target.value })}
        >
          {choices.voices.map(({ id, label }) => (
            <option key={id} value={id}>
              {label}
            </option>
          ))}
        </select>
        <button
          onClick={() =>
            void command("computer_sample", {
              voice: draft.voice,
              quality: draft.quality,
            })
          }
        >
          Play
        </button>
      </Row>
      {!system && (
        <>
          <Row
            title="Supertonic 3"
            note={
              percent === undefined
                ? "Uses about 500 MB of memory while it speaks."
                : `Downloading, ${percent}%`
            }
          >
            {choices.speech ? (
              <span className="tag ok with-icon">
                <Check size={14} />
                Installed
              </span>
            ) : (
              <button
                disabled={percent !== undefined}
                onClick={() => {
                  setPercent(0);
                  void command("computer_speech")
                    .then(onChoices)
                    .then(() => setPercent(undefined));
                }}
              >
                Download, {size} MB
              </button>
            )}
          </Row>
          <Row title="Quality">
            <Select
              label="Voice quality"
              value={draft.quality}
              options={QUALITY}
              onChange={(quality) => onChange({ quality })}
            />
          </Row>
        </>
      )}
    </>
  );
}

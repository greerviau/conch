import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ShortcutRecorder } from "./Setup";
import { Check, Close, Plus } from "./icons";
import { Row, Toggle } from "./ui";
import type { Choices, ComputerUse, WakeModel } from "./types";

const EARLY: [ComputerUse["early"], string, string][] = [
  ["nothing", "Wait", "Conch begins when you have finished."],
  [
    "prepare",
    "Get ready",
    "Conch starts the assistant, reads the window, and opens an app you name. Everything else waits until you have finished.",
  ],
  [
    "act",
    "Start working",
    "The assistant gets your words as you say them and begins to open and find things. It types, sends, and asks only when you have finished. This uses more of your assistant's limits.",
  ],
];
const SENSITIVITY: [ComputerUse["sensitivity"], string][] = [
  ["low", "Low"],
  ["balanced", "Balanced"],
  ["high", "High"],
];
const QUALITY: [ComputerUse["quality"], string][] = [
  ["fast", "Fast"],
  ["balanced", "Balanced"],
  ["best", "Best"],
];
/** The longest wake word, and the most of them, that Conch keeps. */
const LONGEST = 40;
const MOST = 8;

function Select<T extends string>({
  label,
  value,
  options,
  onChange,
}: {
  label: string;
  value: T;
  options: readonly (readonly [T, string, ...string[]])[];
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
}) {
  const early =
    draft.assistant === "hermes" && draft.early === "act"
      ? "Hermes gets only whole requests, because Conch cannot stop the tools it has of its own. Until you have finished, Conch only gets ready."
      : EARLY.find(([id]) => id === draft.early)?.[2];
  return (
    <>
      <h2>Listening</h2>
      <div className="rows">
        <Row
          title="Shortcut"
          note="Opens the widget in any app and listens. Conch sends your request when you stop speaking, or when you let go if you hold it."
        >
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
          note={
            'After a request Conch goes on listening, until you click Stop listening, close the widget, or say "stop listening". Say "mute" to pause it.'
          }
        >
          <Toggle
            label="Keep mic open"
            checked={draft.keep_open}
            onChange={(keep_open) => onChange({ keep_open })}
          />
        </Row>
        <Row title="While you speak" note={early}>
          <Select
            label="While you speak"
            value={draft.early}
            options={EARLY}
            onChange={(early) => onChange({ early })}
          />
        </Row>
        <Judge draft={draft} onChange={onChange} />
      </div>
      <WakeWords draft={draft} onChange={onChange} />
      <h2>Answers</h2>
      <div className="rows">
        <Row
          title="Point at things"
          note="Conch circles what it talks about on your screen."
        >
          <Toggle
            label="Point at things"
            checked={draft.point}
            onChange={(point) => onChange({ point })}
          />
        </Row>
        <Row
          title="Speak answers"
          note="Answers always show in the widget. The voice is made on this Mac."
        >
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
      </div>
      <h2>Interrupt a task</h2>
      <p className="note">
        Speak or start typing to pause it, and send a new request to redirect
        it. Press Esc in any app, or click Stop, to end it.
        {(draft.keep_open || draft.wake) && ' You can also say "stop".'}
      </p>
      <h2>Dictation comes first</h2>
      <p className="note">
        A task waits while you dictate, and Conch listens to nothing else.
      </p>
    </>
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
          Jev, a model of TypeSafe, decides which words are meant for Conch and
          when you have finished. It gets what you say to Conch and what the
          open mic hears. Set JEV_API_KEY in your shell profile. Conch never
          saves it.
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
  const last = words.length + models.length === 1;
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
  const remove = (name: string, patch: Partial<ComputerUse>) => (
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
    <>
      <h2>Wake words</h2>
      <div className="rows">
        <Row
          title="Listen for a wake word"
          note="Say it to open the widget and speak. The microphone stays on while Conch runs, and what it hears before a wake word never leaves this Mac."
        >
          <Toggle
            label="Listen for a wake word"
            checked={draft.wake}
            onChange={(wake) => onChange({ wake })}
          />
        </Row>
        {words.map((word) => (
          <Row key={word} title={word}>
            {remove(word, {
              wake_words: words.filter((other) => other !== word),
            })}
          </Row>
        ))}
        {models.map((model) => (
          <Row key={model.file} title={model.name} note="openWakeWord file">
            {remove(`the file ${model.name}`, {
              wake_models: models.filter((other) => other !== model),
            })}
          </Row>
        ))}
      </div>
      <form
        className="manual"
        onSubmit={(e) => {
          e.preventDefault();
          onChange({ wake_words: [...words, wanted] });
          setText("");
        }}
      >
        <input
          aria-label="Wake word"
          placeholder="Wake word, such as Hey Conch"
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
        <button
          type="button"
          disabled={busy || models.length >= MOST}
          onClick={() => void add()}
        >
          {busy ? "Adding" : "Add .onnx file"}
        </button>
      </form>
      {problem && (
        <p className="error" role="alert">
          {problem}
        </p>
      )}
      <p className="note">
        Type any phrase of two or more words, or add a model that you trained
        with openWakeWord.
      </p>
      <div className="rows">
        <Row
          title="Sensitivity"
          note="Higher hears a wake word that you mumble, and is set off by mistake more often."
        >
          <Select
            label="Sensitivity"
            value={draft.sensitivity}
            options={SENSITIVITY}
            onChange={(sensitivity) => onChange({ sensitivity })}
          />
        </Row>
      </div>
    </>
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
            : "Until the voice is downloaded, Conch speaks with the macOS voice."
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
                ? "The model behind these voices. It uses about 500 MB of memory while it speaks."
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
          <Row
            title="Quality"
            note="Better quality takes longer to start speaking."
          >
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

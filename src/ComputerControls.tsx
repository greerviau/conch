import { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { ShortcutRecorder } from "./Setup";
import { Check, Close, Plus } from "./icons";
import { Row, Toggle } from "./ui";
import type { Choices, ComputerUse, Listening } from "./types";

const LISTENING: [Listening, string, string][] = [
  [
    "push_to_talk",
    "Push to talk",
    "Hold the shortcut while you speak. Tap it to open the widget and type.",
  ],
  [
    "toggle",
    "Toggle",
    "Press the shortcut to start speaking, and again when you have finished.",
  ],
  [
    "open_mic",
    "Open mic",
    'The microphone stays on and Conch waits for a wake word. It discards everything else on this Mac. Say "mute" while it works, or click the microphone in the widget, to turn it off.',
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
  const open = draft.listening === "open_mic";
  const how = LISTENING.find(([id]) => id === draft.listening);
  return (
    <>
      <h2>Listening</h2>
      <div className="rows">
        <Row title="How Conch listens" note={how?.[2]}>
          <Select
            label="How Conch listens"
            value={draft.listening}
            options={LISTENING}
            onChange={(listening) => onChange({ listening })}
          />
        </Row>
        <Row
          title="Shortcut"
          note={
            open
              ? "Opens the widget in any app, and hides it again."
              : "Works in any app."
          }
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
          title="Start while I speak"
          note="Opens apps and reads windows early. Conch waits for your whole request before it clicks, types, or sends."
        >
          <Toggle
            label="Start while I speak"
            checked={draft.early}
            onChange={(early) => onChange({ early })}
          />
        </Row>
      </div>
      {open && <WakeWords draft={draft} onChange={onChange} />}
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
        {open && ' You can also say "stop".'}
      </p>
      <h2>Dictation comes first</h2>
      <p className="note">
        A task waits while you dictate, and Conch listens to nothing else.
      </p>
    </>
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
  const words = draft.wake_words;
  const wanted = text.trim().split(/\s+/).join(" ");
  const taken = words.some(
    (word) => word.toLowerCase() === wanted.toLowerCase(),
  );
  return (
    <>
      <h2>Wake words</h2>
      <p className="note">
        Use two or more words. Short or common phrases set Conch off by mistake.
        Detection runs on this Mac.
      </p>
      <div className="rows">
        {words.map((word) => (
          <Row key={word} title={word}>
            <button
              className="icon"
              aria-label={`Remove ${word}`}
              title="Remove"
              disabled={words.length === 1}
              onClick={() =>
                onChange({
                  wake_words: words.filter((other) => other !== word),
                })
              }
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
      </form>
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
        <Row
          title="Keep listening after an answer"
          note="For 10 seconds you need no wake word."
        >
          <Toggle
            label="Keep listening after an answer"
            checked={draft.follow_up}
            onChange={(follow_up) => onChange({ follow_up })}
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

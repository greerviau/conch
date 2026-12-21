import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Ref } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Bars } from "./Bars";
import { shortcutLabel } from "./Setup";
import { Check, Close, Mic, MicOff, Spinner, Stop } from "./icons";
import type { Board, Look, Sight } from "./types";

/** The steps shown at once. Earlier ones scroll away. */
const STEPS = 4;
export const EMPTY: Board = {
  state: "idle",
  phase: null,
  app: "",
  steps: [],
  question: null,
  reply: "",
  saved: "",
  onscreen: false,
};

export const SILENT: Sight = {
  state: "off",
  open: false,
  on: false,
  words: "",
  notice: "",
  wake: "",
  yes: "",
  echoes: false,
};

function status({ state, phase, app, question }: Board, sight: Sight) {
  if (sight.state === "listening") return "Listening";
  if (sight.state === "finishing") return "One moment";
  if (question) return question.app ? `Review in ${question.app}` : "Review";
  switch (state) {
    case "idle":
      return "Ask Conch";
    case "done":
      return "Done";
    case "stopped":
      return "Stopped";
    case "failed":
      return "Conch could not finish";
    case "working":
      if (phase === "typing") return "Paused while you type";
      if (phase === "speaking") return "Paused while you speak";
      if (phase === "dictating") return "Paused while you dictate";
      if (phase === "mouse") return "Paused while you work";
      return app ? `Working in ${app}` : "Working";
  }
}
/** What the line of the small widget says until the user types. */
function line(board: Board, sight: Sight) {
  if (sight.state === "listening" || sight.state === "finishing")
    return status(board, sight);
  if (board.question) return "Type to interrupt";
  switch (board.state) {
    case "idle":
      if (sight.state === "live") return "Listening";
      if (sight.state === "muted") return "Muted";
      if (sight.state === "waiting") return `Say "${sight.wake}"`;
      return "Ask Conch";
    case "done":
    case "failed":
      return "Ask a follow-up";
    default:
      return status(board, sight);
  }
}
const PAUSES = ["typing", "speaking", "dictating", "mouse"];
/** Whether Conch does something now, which the user waits for. */
function busy({ state, phase, question }: Board, sight: Sight) {
  if (sight.state === "finishing") return true;
  if (sight.state === "listening" || question) return false;
  return state === "working" && !PAUSES.includes(phase ?? "");
}
/** Three dots that hop one after the other while Conch works. */
const Dots = () => (
  <span className="dots" aria-hidden="true">
    <span />
    <span />
    <span />
  </span>
);
/** The signs of macOS for the keys of a shortcut, in the order of its menus. */
const SIGNS: [RegExp, string][] = [
  [/^(Control|Ctrl)$/, "⌃"],
  [/^(Alt|Option)$/, "⌥"],
  [/^Shift$/, "⇧"],
  [/^(CommandOrControl|CmdOrCtrl|Command|Cmd|Super|Meta)$/, "⌘"],
];
function Keys({ shortcut }: { shortcut: string }) {
  const parts = shortcut.split("+");
  const held = SIGNS.filter(([name]) => parts.some((part) => name.test(part)));
  const key = shortcutLabel(parts.at(-1) ?? "", true);
  return (
    <span
      className="keys"
      role="img"
      aria-label={shortcutLabel(shortcut, true)}
    >
      {[...held.map(([, sign]) => sign), key].map((sign) => (
        <kbd key={sign}>{sign}</kbd>
      ))}
    </span>
  );
}
/** How to begin. */
function hint({ state, wake }: Sight, shortcut: string) {
  switch (state) {
    case "live":
      return "The mic is open.";
    case "muted":
      return (
        <>
          Muted. Say "unmute" or press <Keys shortcut={shortcut} />.
        </>
      );
    case "waiting":
      return `Say "${wake}" and your request, or type it.`;
    default:
      return (
        <>
          Press <Keys shortcut={shortcut} /> to talk.
        </>
      );
  }
}
const MARKS = {
  running: <Spinner />,
  done: <Check size={14} />,
  failed: <Close />,
  stopped: <Stop size={14} />,
};
const SPOKEN = {
  running: "",
  done: "",
  failed: "Failed: ",
  stopped: "Stopped: ",
};

/** Shows that the microphone is on, and the voice that it hears. */
function Waves({ on }: { on: boolean }) {
  const [level, setLevel] = useState(0);
  useEffect(() => {
    const heard = listen<number>("computer-level", (e) => setLevel(e.payload));
    return () => void heard.then((stop) => stop());
  }, []);
  useEffect(() => () => setLevel(0), [on]);
  return (
    <div
      className={on ? "waves on" : "waves"}
      role="img"
      aria-label="Microphone on"
      aria-hidden={!on}
    >
      <Bars level={on ? level : 0} />
    </div>
  );
}

/** The widget as it looks for one state of the request. */
function WidgetView({
  small,
  near,
  shortcut,
  board,
  sight,
  talking,
  draft,
  problem,
  entry,
  onDraft,
  onSubmit,
  onStop,
  onHide,
  onAnswer,
  onUndo,
  onListen,
  echoes,
  onAllow,
  onRefuse,
}: {
  /** Whether the widget is one line, which grows only for what needs the user. */
  small: boolean;
  /** Whether the pointer moved over the widget since it opened, which shows its close button. */
  near: boolean;
  shortcut: string;
  board: Board;
  sight: Sight;
  /** Whether Conch speaks an answer. */
  talking: boolean;
  /** The text in the entry. */
  draft: string;
  /** Why the last submit was refused. */
  problem: string;
  entry: Ref<HTMLInputElement>;
  onDraft: (text: string) => void;
  onSubmit: () => void;
  onStop: () => void;
  onHide: () => void;
  onAnswer: (question: number, yes: boolean) => void;
  /** Takes back what Conch remembered. */
  onUndo: () => void;
  /** The microphone button. */
  onListen: () => void;
  /** Whether to say that the microphone also hears what the Mac plays. */
  echoes: boolean;
  /** Opens the access that ends it, or hides the line about it. */
  onAllow: () => void;
  onRefuse: () => void;
}) {
  const { state, question, reply, onscreen, saved } = board;
  const working = state === "working";
  const hearing = sight.state === "listening" || sight.state === "finishing";
  const active = working || talking || hearing;
  const muted = sight.state === "muted" && !active;
  const stops = active || (sight.open && !muted);
  const shown = stops ? "stop" : muted ? "muted" : "microphone";
  const label = {
    stop: active ? "Stop" : "Stop listening",
    muted: "Unmute",
    microphone: "Speak",
  }[shown];
  // A finished request shows its answer. What it did matters only when it did not finish.
  const steps = state === "done" || small ? [] : board.steps.slice(-STEPS);
  const shell = <span className="shell" />;
  const hide = !working && (
    <button
      className="icon"
      aria-label="Hide widget"
      title="Hide"
      onClick={onHide}
    >
      <Close />
    </button>
  );
  const free = reply && !question && !hearing;
  const answer = free && !onscreen;
  const kept = saved && !question && !hearing;
  const body =
    !small || question || answer || kept || problem || sight.notice || echoes;
  return (
    <section
      className={["widget", small && "small", near && "near"]
        .filter(Boolean)
        .join(" ")}
      aria-label="Conch computer use"
    >
      {small ? (
        hide
      ) : (
        <header>
          {shell}
          <h1>
            <span role="status">{status(board, sight)}</span>
          </h1>
          {hide}
        </header>
      )}
      {body && (
        <div
          className="widget-body"
          role="region"
          aria-label="Request details"
          tabIndex={answer ? 0 : undefined}
        >
          {hearing && !small && (
            <p className="reply heard" aria-live="off">
              {sight.words || "..."}
            </p>
          )}
          {!small &&
            (state === "idle" || sight.state === "muted") &&
            !hearing &&
            !sight.notice && <p className="note">{hint(sight, shortcut)}</p>}
          {sight.notice && !hearing && (
            <p className="note" aria-live="polite">
              {sight.notice}
            </p>
          )}
          {question ? (
            <div className="ask" role="group" aria-label="Approval">
              <h2>{question.step}?</h2>
              {(question.app || question.window) && (
                <p className="note">
                  {[question.app, question.window].filter(Boolean).join(" / ")}
                </p>
              )}
              {question.fields.length > 0 && (
                <div
                  className="fields"
                  role="region"
                  aria-label="Window fields"
                  tabIndex={0}
                  key={question.number}
                >
                  {question.fields.map((field, i) => (
                    <p key={i}>{field}</p>
                  ))}
                </div>
              )}
              {question.reason && (
                <p className="note">
                  Conch asks because it would {question.reason}.
                </p>
              )}
              {question.partial && (
                <p className="warning">
                  Conch could read only part of this window. Check the rest
                  there.
                </p>
              )}
              <div className="actions">
                <button
                  className="primary"
                  onClick={() => onAnswer(question.number, true)}
                >
                  Allow once
                </button>
                <button onClick={() => onAnswer(question.number, false)}>
                  Do not allow
                </button>
              </div>
              {sight.yes && !sight.notice && (
                <p className="note">Or say "{sight.yes}".</p>
              )}
            </div>
          ) : (
            steps.length > 0 && (
              <ol>
                {steps.map((step, i) => (
                  <li key={i} className={step.state}>
                    {MARKS[step.state]}
                    <span>
                      <span className="sr-only">{SPOKEN[step.state]}</span>
                      {step.text}
                    </span>
                  </li>
                ))}
              </ol>
            )
          )}
          {free && onscreen && !small && (
            <p className="note">The answer is on the screen.</p>
          )}
          {answer && (
            <p
              className={small && state === "failed" ? "error" : "reply"}
              aria-live="polite"
            >
              {reply}
            </p>
          )}
          {kept && (
            <p className="saved" aria-live="polite">
              <span>Remembered: {saved}</span>
              <button className="link" onClick={onUndo}>
                Undo
              </button>
            </p>
          )}
          {echoes && (
            <p className="echoes" aria-live="polite">
              <span>Conch also hears what your Mac plays.</span>
              <button
                className="link"
                aria-label="Allow System audio"
                onClick={onAllow}
              >
                Allow
              </button>
              <button className="link" onClick={onRefuse}>
                Not now
              </button>
            </p>
          )}
          {problem && (
            <p className="error" role="alert">
              {problem}
            </p>
          )}
        </div>
      )}
      <form
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit();
        }}
      >
        {small && shell}
        {small && !draft && (
          <span className="hint">
            <span role="status">{line(board, sight)}</span>
            {busy(board, sight) && <Dots />}
          </span>
        )}
        <input
          ref={entry}
          type="text"
          aria-label="Request"
          autoComplete="off"
          placeholder={
            small
              ? undefined
              : working
                ? "Type to interrupt"
                : state === "idle"
                  ? "Type a request"
                  : "Ask a follow-up"
          }
          value={draft}
          onChange={(e) => onDraft(e.target.value)}
        />
        <Waves on={sight.on} />
        {/* Every icon stays in the button, so one can turn into the other. */}
        <button
          type="button"
          className="control"
          aria-label={label}
          title={label}
          onClick={stops ? onStop : onListen}
        >
          <span className={shown === "microphone" ? "shown" : ""}>
            <Mic size={18} />
          </span>
          <span className={shown === "muted" ? "muted shown" : "muted"}>
            <MicOff />
          </span>
          <span className={shown === "stop" ? "stop shown" : "stop"}>
            <Stop size={20} />
          </span>
        </button>
      </form>
    </section>
  );
}

/** The floating widget: shows the request that runs and sends the next one. */
export function Widget() {
  const [board, setBoard] = useState(EMPTY);
  const [sight, setSight] = useState(SILENT);
  const [look, setLook] = useState<Look>({ small: true, shortcut: "" });
  const [talking, setTalking] = useState(false);
  const [draft, setDraft] = useState("");
  const [problem, setProblem] = useState("");
  /** Whether the user does not want to hear of the sound of the Mac until Conch starts again. */
  const [refused, setRefused] = useState(false);
  const root = useRef<HTMLElement>(null);
  const entry = useRef<HTMLInputElement>(null);
  const size = useRef("");
  /** Whether the pointer is over the widget. macOS tells, because WebKit hears nothing of the
   * pointer while Conch is not the app in front, and keeps where it was. */
  const [near, setNear] = useState(false);
  /** The button under the pointer, which looks so through its `data-hover`. */
  const hovered = useRef<Element>(null);
  /** Whether the last press moved the widget, which macOS tells after the button went up. */
  const dragged = useRef(false);
  /** Whether the keyboard is in the answer, which then scrolls with the keys. */
  const [reading, setReading] = useState(false);
  const hearing = sight.state === "listening" || sight.state === "finishing";
  const stops = board.state === "working" || talking || hearing;
  const ended = board.state !== "idle" && board.state !== "working";
  const unread =
    ended &&
    !board.onscreen &&
    !talking &&
    !hearing &&
    !near &&
    !reading &&
    !draft;
  const run = (name: string, args?: Record<string, unknown>) =>
    invoke(name, args).then(
      () => {
        setProblem("");
        return true;
      },
      (error) => {
        setProblem(String(error));
        return false;
      },
    );
  /** Gives the keyboard back to the app in front. */
  const release = () => {
    (document.activeElement as HTMLElement | null)?.blur();
    void invoke("computer_release").catch(() => undefined);
  };
  useEffect(() => {
    document.documentElement.classList.add("widget-surface");
    let changed = false;
    const heard = listen<Board>("computer-state", (e) => {
      changed = true;
      setBoard(e.payload);
    });
    let listened = false;
    const seen = listen<Sight>("computer-voice", (e) => {
      listened = true;
      setSight(e.payload);
    });
    const talked = listen<boolean>("computer-talking", (e) =>
      setTalking(e.payload),
    );
    let at: [number, number] | null = null;
    const mark = () => {
      const under = at && document.elementFromPoint(...at)?.closest("button");
      hovered.current?.removeAttribute("data-hover");
      under?.setAttribute("data-hover", "");
      hovered.current = under ?? null;
    };
    const pointer = (e: Event) => {
      at = (e as CustomEvent<typeof at>).detail;
      setNear(at !== null);
      mark();
    };
    // What scrolls moves under a pointer that stands still. The event does not bubble.
    document.addEventListener("scroll", mark, true);
    window.addEventListener("conch-near", pointer);
    // The button can go up outside, where the page sees no click that gives the keyboard back.
    const moved = () => {
      dragged.current = true;
      release();
    };
    window.addEventListener("conch-dragged", moved);
    let looked = false;
    const changes = listen<Look>("computer-look", (e) => {
      looked = true;
      setLook(e.payload);
    });
    // An event that came first is newer than this answer.
    invoke<Board>("computer_state")
      .then((board) => !changed && setBoard(board))
      .catch((error) => setProblem(String(error)));
    invoke<Sight>("computer_voice")
      .then((sight) => !listened && sight && setSight(sight))
      .catch(() => undefined);
    invoke<Look>("computer_look")
      .then((look) => !looked && look && setLook(look))
      .catch(() => undefined);
    return () => {
      void changes.then((stop) => stop());
      void heard.then((stop) => stop());
      void seen.then((stop) => stop());
      void talked.then((stop) => stop());
      window.removeEventListener("conch-near", pointer);
      document.removeEventListener("scroll", mark, true);
      window.removeEventListener("conch-dragged", moved);
    };
  }, []);
  // A draft pauses the request, so nothing happens while the user types a correction. Hiding
  // the widget ends the pause and keeps the draft, so each change and each return tells again.
  useEffect(() => {
    const tell = () =>
      void invoke("computer_drafting", { yes: draft !== "" }).catch(
        () => undefined,
      );
    tell();
    window.addEventListener("focus", tell);
    return () => window.removeEventListener("focus", tell);
  }, [draft]);
  // An answer leaves by itself, but not while the user does something with it.
  useEffect(() => {
    if (!unread) return;
    let timer: number | undefined;
    let current = true;
    void invoke<number>("computer_linger").then(
      (seconds) => {
        if (!current || !seconds) return;
        timer = window.setTimeout(
          () => void invoke("computer_clear").catch(() => undefined),
          seconds * 1000,
        );
      },
      () => undefined,
    );
    return () => {
      current = false;
      window.clearTimeout(timer);
    };
  }, [unread, board]);
  // A button that goes away with the keyboard tells nobody.
  useEffect(() => {
    setReading(document.activeElement?.closest(".widget-body") != null);
  }, [board]);
  // The window has no size of its own. It takes the height of the page and the width of the look.
  useLayoutEffect(() => {
    const { small } = look;
    const height = root.current?.offsetHeight ?? 0;
    const next = `${small} ${height}`;
    if (next === size.current) return;
    size.current = next;
    void invoke("computer_fit", { small, height }).catch(() => undefined);
  });
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      if (stops) void run("computer_stop");
      release();
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [stops]);
  return (
    <main
      ref={root}
      className={look.small ? "small-widget" : undefined}
      onMouseDown={(e) => {
        // Controls and text keep the pointer. The rest moves the window with it.
        const target = e.target as Element;
        if (e.button !== 0 || target.closest("button, input, .widget-body"))
          return;
        e.preventDefault();
        dragged.current = false;
        void invoke("computer_drag").catch(() => undefined);
      }}
      onFocus={(e) => setReading(e.target.closest(".widget-body") !== null)}
      onBlur={() => setReading(false)}
      onClick={(e) => {
        // Every click gives the widget the keyboard. Only typing and copying need it, and a
        // button that was pressed with the keyboard, which counts as no click.
        const copies = !getSelection()?.isCollapsed;
        // The empty field lies under the line that says what goes on.
        const field = (e.target as Element).closest(".hint");
        if (e.detail && field && !dragged.current) {
          entry.current?.focus();
          return;
        }
        if (e.detail && e.target !== entry.current && !copies) release();
      }}
    >
      <WidgetView
        small={look.small}
        near={near}
        shortcut={look.shortcut}
        board={board}
        sight={sight}
        talking={talking}
        draft={draft}
        problem={problem}
        entry={entry}
        onDraft={setDraft}
        onSubmit={() => {
          const request = draft.trim();
          if (!request) return;
          setDraft("");
          release();
          void run("computer_submit", { request }).then(
            (sent) => sent || setDraft((later) => later || request),
          );
        }}
        onStop={() => {
          // The button ends everything. Escape leaves a microphone that is kept open on.
          if (stops) void run("computer_stop");
          if (sight.open) void run("computer_mic_off");
        }}
        onHide={() => {
          setNear(false);
          void run("computer_hide");
        }}
        onUndo={() => void run("computer_forget")}
        onListen={() => void run("computer_listen")}
        echoes={sight.echoes && !refused && !board.question}
        onAllow={() => void run("computer_sound")}
        onRefuse={() => setRefused(true)}
        onAnswer={(question, yes) => {
          void run("computer_answer", { question, yes });
        }}
      />
    </main>
  );
}

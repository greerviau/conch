import { useEffect, useLayoutEffect, useRef, useState } from "react";
import type { Ref } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { Check, Close, Spinner, Stop, Up } from "./icons";
import type { Board } from "./types";

/** The steps shown at once. Earlier ones scroll away. */
const STEPS = 4;
export const EMPTY: Board = {
  state: "idle",
  phase: null,
  app: "",
  steps: [],
  question: null,
  reply: "",
};

function status({ state, phase, app, question }: Board) {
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
      if (phase === "dictating") return "Paused while you dictate";
      return app ? `Working in ${app}` : "Working";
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

/** The widget as it looks for one state of the request. */
export function WidgetView({
  board,
  draft = "",
  problem = "",
  entry,
  onDraft,
  onSubmit,
  onStop,
  onHide,
  onAnswer,
}: {
  board: Board;
  /** The text in the entry. */
  draft?: string;
  /** Why the last submit was refused. */
  problem?: string;
  entry?: Ref<HTMLInputElement>;
  onDraft?: (text: string) => void;
  onSubmit?: () => void;
  onStop?: () => void;
  onHide?: () => void;
  onAnswer?: (question: number, yes: boolean) => void;
}) {
  const { state, question, reply } = board;
  const working = state === "working";
  // A finished request shows its answer. What it did matters only when it did not finish.
  const steps = state === "done" ? [] : board.steps.slice(-STEPS);
  return (
    <section className="widget" aria-label="Conch computer use">
      <header data-tauri-drag-region>
        <img src="/icon.svg" alt="" data-tauri-drag-region />
        <b role="status" data-tauri-drag-region>
          {status(board)}
        </b>
        {!working && (
          <button
            className="icon"
            aria-label="Hide widget"
            title="Hide"
            onClick={onHide}
          >
            <Close />
          </button>
        )}
      </header>
      <div className="widget-body">
        {state === "idle" && (
          <p className="note">Type what you want done in your apps.</p>
        )}
        {question ? (
          <div className="ask" role="group" aria-label="Approval">
            <h2>{question.step}?</h2>
            {question.app && (
              <p className="note">
                {question.app}
                {question.window && ` / ${question.window}`}
              </p>
            )}
            {question.fields.map((field, i) => (
              <p className="field" key={i}>
                {field}
              </p>
            ))}
            {question.reason && (
              <p className="note">
                Conch asks because it would {question.reason}.
              </p>
            )}
            {question.partial && (
              <p className="note">
                Conch could read only part of this window. Check the rest there.
              </p>
            )}
            <div className="actions">
              <button
                className="primary"
                onClick={() => onAnswer?.(question.number, true)}
              >
                Allow once
              </button>
              <button
                className="ghost"
                onClick={() => onAnswer?.(question.number, false)}
              >
                Do not allow
              </button>
            </div>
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
        {reply && !question && (
          <p className="reply" aria-live="polite">
            {reply}
          </p>
        )}
        {state === "stopped" && (
          <p className="note">What Conch did before the stop stays.</p>
        )}
        {problem && (
          <p className="error" role="alert">
            {problem}
          </p>
        )}
      </div>
      <form
        onSubmit={(e) => {
          e.preventDefault();
          onSubmit?.();
        }}
      >
        <input
          ref={entry}
          type="text"
          aria-label="Request"
          autoComplete="off"
          placeholder={
            working
              ? "Type to interrupt"
              : state === "idle"
                ? "Type a request"
                : "Ask a follow-up"
          }
          value={draft}
          onChange={(e) => onDraft?.(e.target.value)}
        />
        {(!working || draft) && (
          <button
            className="icon"
            aria-label="Send request"
            title="Send"
            disabled={!draft.trim()}
          >
            <Up />
          </button>
        )}
        {working && (
          <button type="button" className="stop" onClick={onStop}>
            <Stop size={14} />
            Stop <kbd>Esc</kbd>
          </button>
        )}
      </form>
    </section>
  );
}

/** The floating widget: shows the request that runs and sends the next one. */
export function Widget() {
  const [board, setBoard] = useState(EMPTY);
  const [draft, setDraft] = useState("");
  const [problem, setProblem] = useState("");
  const root = useRef<HTMLDivElement>(null);
  const entry = useRef<HTMLInputElement>(null);
  const height = useRef(0);
  const working = board.state === "working";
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
  useEffect(() => {
    document.documentElement.classList.add("widget-surface");
    let changed = false;
    const heard = listen<Board>("computer-state", (e) => {
      changed = true;
      setBoard(e.payload);
    });
    const focused = listen("computer-focus", () => entry.current?.focus());
    // An event that came first is newer than this answer.
    invoke<Board>("computer_state")
      .then((board) => !changed && setBoard(board))
      .catch((error) => setProblem(String(error)));
    return () => {
      void heard.then((stop) => stop());
      void focused.then((stop) => stop());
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
  // The window has no size of its own; it takes the height of the page.
  useLayoutEffect(() => {
    const next = root.current?.offsetHeight ?? 0;
    if (next === height.current) return;
    height.current = next;
    void invoke("computer_fit", { height: next }).catch(() => undefined);
  });
  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (e.key !== "Escape" || e.isComposing) return;
      e.preventDefault();
      void run(working ? "computer_stop" : "computer_hide");
    };
    window.addEventListener("keydown", key);
    return () => window.removeEventListener("keydown", key);
  }, [working]);
  return (
    <div ref={root}>
      <WidgetView
        board={board}
        draft={draft}
        problem={problem}
        entry={entry}
        onDraft={setDraft}
        onSubmit={() => {
          const request = draft.trim();
          if (!request) return;
          setDraft("");
          void run("computer_submit", { request }).then(
            (sent) => sent || setDraft((later) => later || request),
          );
        }}
        onStop={() => {
          void run("computer_stop");
          entry.current?.focus();
        }}
        onHide={() => void run("computer_hide")}
        onAnswer={(question, yes) => {
          void run("computer_answer", { question, yes });
          entry.current?.focus();
        }}
      />
    </div>
  );
}

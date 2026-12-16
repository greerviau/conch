import { useId, type ReactNode } from "react";
import { Check, Close } from "./icons";

/** An error or notice above a page, with a button that hides it. */
export function Banner({
  kind,
  onDismiss,
  children,
}: {
  kind: "error" | "notice";
  onDismiss: () => void;
  children: ReactNode;
}) {
  return (
    <div
      role={kind === "error" ? "alert" : "status"}
      className={`banner ${kind}`}
    >
      {kind === "notice" && <Check size={16} />}
      <span>{children}</span>
      <button
        className="dismiss"
        aria-label="Dismiss"
        title="Dismiss"
        onClick={onDismiss}
      >
        <Close size={13} />
      </button>
    </div>
  );
}

/** The title of a page, with an optional action at its end. */
export function PageHead({
  title,
  children,
}: {
  title: string;
  children?: ReactNode;
}) {
  return (
    <header className="page-head">
      <h1>{title}</h1>
      {children}
    </header>
  );
}

/**
 * The part of a page that scrolls, while the heading, tabs, and controls around it stay put.
 * Give a `label` when it holds only text, so the keyboard can reach it to scroll, and a
 * `key` that changes with the content when new content should start at the top.
 */
export function Scroll({
  label,
  children,
}: {
  label?: string;
  children: ReactNode;
}) {
  return (
    <div
      className="scroll"
      role={label && "region"}
      aria-label={label}
      tabIndex={label ? 0 : undefined}
    >
      <div>{children}</div>
    </div>
  );
}

/** The links between the parts of one page. */
export function SubPages<T extends string>({
  label,
  names,
  value,
  onChange,
}: {
  label: string;
  names: readonly T[];
  value: T;
  onChange: (name: T) => void;
}) {
  return (
    <nav className="subpages" aria-label={label}>
      {names.map((name) => (
        <button
          key={name}
          aria-current={name === value ? "page" : undefined}
          onClick={() => onChange(name)}
        >
          {name}
        </button>
      ))}
    </nav>
  );
}

/** A named set of related settings. */
export function Group({
  title,
  children,
}: {
  title: string;
  children: ReactNode;
}) {
  const id = useId();
  return (
    <div className="group" role="group" aria-labelledby={id}>
      <h2 id={id}>{title}</h2>
      <div className="rows">{children}</div>
    </div>
  );
}

export function Row({
  title,
  note,
  children,
}: {
  title: string;
  note?: ReactNode;
  children?: ReactNode;
}) {
  return (
    <div className="row">
      <div className="row-text">
        <b>{title}</b>
        {note && <span>{note}</span>}
      </div>
      {children && <div className="row-control">{children}</div>}
    </div>
  );
}

export function Toggle({
  checked,
  onChange,
  label,
  disabled = false,
}: {
  checked: boolean;
  onChange: (checked: boolean) => void;
  label: string;
  disabled?: boolean;
}) {
  return (
    <label className="toggle">
      <input
        type="checkbox"
        aria-label={label}
        checked={checked}
        disabled={disabled}
        onChange={(e) => onChange(e.target.checked)}
      />
      <span aria-hidden="true" />
    </label>
  );
}

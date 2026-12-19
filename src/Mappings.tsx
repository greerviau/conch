import { useEffect, useRef } from "react";
import { Arrow, Book, Close, Plus } from "./icons";
import { Scroll, Toggle } from "./ui";
import { folderName, orphaned } from "./types";
import type { Mapping, Repository } from "./types";
export function Mappings({
  mappings,
  repositories,
  onChange,
}: {
  mappings: Mapping[];
  repositories: Repository[];
  onChange: (mappings: Mapping[]) => void;
}) {
  const names = repositories.map((r) => folderName(r.root));
  const label = (r: Repository, i: number) =>
    names.filter((n) => n === names[i]).length > 1 ? r.root : names[i];
  const update = (index: number, patch: Partial<Mapping>) =>
    onChange(mappings.map((m, i) => (i === index ? { ...m, ...patch } : m)));
  const list = useRef<HTMLDivElement>(null);
  const added = useRef(false);
  // A new row goes below the ones on screen, so the cursor moves there and scrolls to it.
  useEffect(() => {
    if (!added.current) return;
    added.current = false;
    list.current
      ?.querySelector<HTMLInputElement>(".mapping:last-child input:not([type])")
      ?.focus();
  }, [mappings.length]);
  const add = () => {
    added.current = true;
    onChange([
      ...mappings,
      { phrase: "", replacement: "", repository: null, enabled: true },
    ]);
  };
  return (
    <>
      {mappings.length === 0 ? (
        <div className="empty">
          <span className="tile">
            <Book size={22} />
          </span>
          <h2>No mappings yet</h2>
          <p>Replace a phrase like &quot;git hub&quot; with GitHub.</p>
          <button className="primary" onClick={add}>
            <Plus />
            Add mapping
          </button>
        </div>
      ) : (
        <>
          <p className="intro">
            The longest phrase wins. Repository mappings override global ones.
          </p>
          <div className="mapping head" aria-hidden="true">
            <span />
            <span>Spoken phrase</span>
            <span />
            <span>Replacement</span>
            <span>Scope</span>
            <span />
          </div>
          <Scroll>
            <div ref={list}>
              {mappings.map((m, i) => (
                <div
                  role="group"
                  aria-label={`Mapping ${i + 1}`}
                  className={`mapping${m.enabled ? "" : " off"}`}
                  key={i}
                >
                  <Toggle
                    label="Enabled"
                    checked={m.enabled}
                    onChange={(enabled) => update(i, { enabled })}
                  />
                  <input
                    aria-label="Spoken phrase"
                    value={m.phrase}
                    placeholder="Spoken phrase"
                    onChange={(e) => update(i, { phrase: e.target.value })}
                  />
                  <span className="arrow" aria-hidden="true">
                    <Arrow />
                  </span>
                  <input
                    aria-label="Replacement"
                    className="code"
                    value={m.replacement}
                    placeholder="Replacement"
                    onChange={(e) => update(i, { replacement: e.target.value })}
                  />
                  <select
                    aria-label="Scope"
                    value={m.repository ?? ""}
                    onChange={(e) =>
                      update(i, { repository: e.target.value || null })
                    }
                  >
                    <option value="">Global</option>
                    {orphaned(m, repositories) && (
                      <option value={m.repository ?? ""}>
                        Removed repository
                      </option>
                    )}
                    {repositories.map((r, n) => (
                      <option key={r.id} value={r.id}>
                        {label(r, n)}
                      </option>
                    ))}
                  </select>
                  <button
                    className="icon"
                    aria-label="Remove mapping"
                    title="Remove mapping"
                    onClick={() => onChange(mappings.filter((_, n) => n !== i))}
                  >
                    <Close />
                  </button>
                </div>
              ))}
            </div>
          </Scroll>
          <div className="add-row">
            <button className="primary" onClick={add}>
              <Plus />
              Add mapping
            </button>
          </div>
        </>
      )}
    </>
  );
}

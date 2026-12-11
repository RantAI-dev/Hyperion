import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import type { Assertion } from "../../lib/types";

type Header = { id: string; name: string; value: string };

/**
 * The endpoint a code scorer lives at, the headers sent with each call, and its time limit.
 * Header rows keep their own ids, so a half-typed name does not lose focus or merge with another.
 */
export function HttpScorerInput({
  id,
  assertion: a,
  placeholder,
  set,
}: {
  id: string;
  assertion: Assertion;
  placeholder: string | undefined;
  set: (patch: Record<string, unknown>) => void;
}) {
  const [headers, setHeaders] = useState<Header[]>(() =>
    Object.entries((a.headers as Record<string, string> | undefined) ?? {}).map(
      ([name, value]) => ({ id: crypto.randomUUID(), name, value }),
    ),
  );
  const update = (next: Header[]) => {
    setHeaders(next);
    const named = next.filter((h) => h.name.trim());
    set({
      headers:
        named.length > 0
          ? Object.fromEntries(named.map((h) => [h.name.trim(), h.value]))
          : undefined,
    });
  };
  const edit = (target: string, patch: Partial<Header>) =>
    update(headers.map((h) => (h.id === target ? { ...h, ...patch } : h)));
  return (
    <div className="inline-stack http-scorer">
      <input
        id={id}
        className="input data"
        type="url"
        aria-label="Scorer URL"
        placeholder={placeholder}
        value={String(a.url ?? "")}
        onChange={(e) => set({ url: e.target.value })}
      />
      {headers.map((h) => (
        <div key={h.id} className="kv-row">
          <input
            className="input data"
            aria-label="Header name"
            placeholder="Authorization"
            value={h.name}
            onChange={(e) => edit(h.id, { name: e.target.value })}
          />
          <input
            className="input data"
            aria-label="Header value"
            placeholder="Bearer {{ secrets.SCORER_TOKEN }}"
            value={h.value}
            onChange={(e) => edit(h.id, { value: e.target.value })}
          />
          <button
            type="button"
            className="icon-btn"
            aria-label={`Remove header ${h.name || "row"}`}
            onClick={() => update(headers.filter((x) => x.id !== h.id))}
          >
            <Trash2 size={15} />
          </button>
        </div>
      ))}
      <div className="http-scorer-foot">
        <button
          type="button"
          className="btn btn-sm btn-ghost"
          onClick={() => update([...headers, { id: crypto.randomUUID(), name: "", value: "" }])}
        >
          <Plus size={14} aria-hidden="true" /> Add header
        </button>
        <label className="inline-field">
          <span>Time limit (ms)</span>
          <input
            className="input input-sm"
            inputMode="numeric"
            placeholder="10000"
            value={a.timeoutMs === undefined ? "" : String(a.timeoutMs)}
            onChange={(e) => {
              const digits = e.target.value.replace(/\D/g, "");
              set({ timeoutMs: digits ? Number(digits) : undefined });
            }}
          />
        </label>
      </div>
      <span className="field-hint">
        Your endpoint gets each trial as JSON and answers with a <code>score</code> from 0 to 1, and
        optionally <code>isPassed</code> and a <code>reason</code>. Write a secret as{" "}
        <code>{"{{ secrets.NAME }}"}</code>.
      </span>
    </div>
  );
}

import { X } from "lucide-react";
import { useId, useRef, useState } from "react";
import type { Assertion } from "../../lib/types";
import {
  GROUPS,
  isJudged,
  KINDS,
  type Kind,
  type KindGroup,
  kindOf,
  LANGUAGES,
} from "./assertionKinds";
import { HttpScorerInput } from "./HttpScorerInput";
import { TemplateInput } from "./TemplateInput";

const list = (text: string) =>
  text
    .split(/[,\n]/)
    .map((s) => s.trim())
    .filter(Boolean);

function blank(type: string): Assertion {
  const kind = kindOf(type);
  switch (kind?.param) {
    case "value":
    case "role":
      return kind.param === "role" ? { type, role: "" } : { type, value: "" };
    case "language":
      return { type, value: "id" };
    case "values":
      return { type, values: [] };
    case "names":
      return { type, names: [] };
    case "tool":
      return { type, name: "" };
    case "toolArgs":
      return { type, name: "", arguments: {} };
    case "toolPattern":
      return { type, pattern: "" };
    case "max":
      return { type, max: 0 };
    case "schema":
      return { type, schema: { type: "object" } };
    case "http":
      return { type, url: "" };
    case "template":
      return { type, template: "", language: "en" };
    default:
      return { type };
  }
}

export function AssertionEditor({
  value,
  onChange,
  limit,
  groups = GROUPS,
  emptyHint = "No checks yet. A case without checks only records the answer.",
}: {
  value: Assertion[];
  onChange: (next: Assertion[]) => void;
  /** Most checks allowed; the picker hides once it is reached. */
  limit?: number;
  /** Groups the picker offers. Rows already present always render, whatever their group. */
  groups?: readonly KindGroup[];
  emptyHint?: string;
}) {
  const [adding, setAdding] = useState("");
  // Assertions have no id of their own. Row keys live here, so editing a row keeps its focus and
  // removing one does not shift the state of the rows below it.
  const keys = useRef<string[]>([]);
  while (keys.current.length < value.length) keys.current.push(crypto.randomUUID());
  keys.current.length = value.length;
  const rows = value.map((a, i) => ({ a, i, key: keys.current[i] ?? "" }));
  const replace = (i: number, a: Assertion) => onChange(value.map((x, j) => (j === i ? a : x)));
  const remove = (i: number) => {
    keys.current.splice(i, 1);
    onChange(value.filter((_, j) => j !== i));
  };
  return (
    <div className="assertions">
      {value.length === 0 ? <p className="muted">{emptyHint}</p> : null}
      <ol className="assertion-list">
        {rows.map((row) => (
          <AssertionRow
            key={row.key}
            assertion={row.a}
            onChange={(next) => replace(row.i, next)}
            onRemove={() => remove(row.i)}
          />
        ))}
      </ol>
      {limit !== undefined && value.length >= limit ? null : (
        <div className="assertion-add">
          <label className="visually-hidden" htmlFor="add-assertion">
            Add a check
          </label>
          <select
            id="add-assertion"
            className="select"
            value={adding}
            onChange={(e) => {
              if (!e.target.value) return;
              onChange([...value, blank(e.target.value)]);
              setAdding("");
            }}
          >
            <option value="">Add a check…</option>
            {groups.map((g) => (
              <optgroup key={g} label={g}>
                {KINDS.filter((k) => k.group === g).map((k) => (
                  <option key={k.type} value={k.type}>
                    {k.label}
                  </option>
                ))}
              </optgroup>
            ))}
          </select>
        </div>
      )}
    </div>
  );
}

function AssertionRow({
  assertion: a,
  onChange,
  onRemove,
}: {
  assertion: Assertion;
  onChange: (a: Assertion) => void;
  onRemove: () => void;
}) {
  const id = useId();
  const kind = kindOf(a.type);
  const judged = isJudged(a.type);
  // A score from 0 to 1 that passes at a threshold, rather than a yes or no.
  const scored = judged || a.type === "similar" || a.type === "http";
  const set = (patch: Record<string, unknown>) => onChange({ ...a, ...patch });
  return (
    <li className="assertion-row">
      <div className="assertion-main">
        <span className="assertion-kind">{kind?.label ?? a.type}</span>
        <ParamInput id={id} kind={kind} assertion={a} set={set} />
      </div>
      <div className="assertion-opts">
        {scored ? (
          <label className="inline-field">
            <span>Pass at</span>
            <input
              className="input input-sm"
              inputMode="decimal"
              aria-label="Minimum score to pass"
              placeholder={a.type === "similar" ? "0.8" : a.type === "template" ? "Its own" : "0.5"}
              value={a.threshold ?? ""}
              onChange={(e) =>
                set({ threshold: e.target.value === "" ? undefined : Number(e.target.value) })
              }
            />
          </label>
        ) : (
          <label className="checkbox">
            <input
              type="checkbox"
              checked={a.negate ?? false}
              onChange={(e) => set({ negate: e.target.checked })}
            />
            Must not
          </label>
        )}
        <button
          type="button"
          className="icon-btn"
          aria-label={`Remove check ${kind?.label ?? a.type}`}
          onClick={onRemove}
        >
          <X size={14} />
        </button>
      </div>
    </li>
  );
}

function ParamInput({
  id,
  kind,
  assertion: a,
  set,
}: {
  id: string;
  kind: Kind | undefined;
  assertion: Assertion;
  set: (patch: Record<string, unknown>) => void;
}) {
  switch (kind?.param) {
    case "value":
      return kind.type === "llm_rubric" ? (
        <textarea
          id={id}
          className="textarea"
          rows={2}
          aria-label="Rubric"
          placeholder={kind.placeholder}
          value={String(a.value ?? "")}
          onChange={(e) => set({ value: e.target.value })}
        />
      ) : (
        <input
          id={id}
          className="input"
          aria-label="Value"
          placeholder={kind.placeholder}
          value={String(a.value ?? "")}
          onChange={(e) => set({ value: e.target.value })}
        />
      );
    case "role":
      return (
        <input
          id={id}
          className="input"
          aria-label="Role"
          placeholder="Customer support for an Indonesian bank"
          value={String(a.role ?? "")}
          onChange={(e) => set({ role: e.target.value })}
        />
      );
    case "language":
      return (
        <select
          id={id}
          className="select"
          aria-label="Language"
          value={String(a.value ?? "id")}
          onChange={(e) => set({ value: e.target.value })}
        >
          {LANGUAGES.map(([code, name]) => (
            <option key={code} value={code}>
              {name}
            </option>
          ))}
        </select>
      );
    case "values":
    case "names": {
      const key = kind.param;
      return (
        <ListInput
          id={id}
          label={key === "names" ? "Tool names, in order" : "Values, comma separated"}
          placeholder={kind.placeholder}
          value={(a[key] as string[] | undefined) ?? []}
          onChange={(next) => set({ [key]: next })}
        />
      );
    }
    case "piiKinds":
      return (
        <ListInput
          id={id}
          label="Only these kinds (empty means all)"
          placeholder="email, phone, credit_card, nik, iban"
          value={(a.kinds as string[] | undefined) ?? []}
          onChange={(next) => set({ kinds: next })}
        />
      );
    case "tool":
      return (
        <input
          id={id}
          className="input data"
          aria-label="Tool name"
          placeholder={kind.placeholder}
          value={String(a.name ?? "")}
          onChange={(e) => set({ name: e.target.value })}
        />
      );
    case "toolPattern":
      return (
        <div className="inline-pair">
          <input
            className="input data"
            aria-label="Tool name"
            placeholder="Any tool"
            value={String(a.name ?? "")}
            onChange={(e) => set({ name: e.target.value || null })}
          />
          <input
            id={id}
            className="input data"
            aria-label="Pattern"
            placeholder={kind.placeholder}
            value={String(a.pattern ?? "")}
            onChange={(e) => set({ pattern: e.target.value })}
          />
        </div>
      );
    case "max":
      return (
        <input
          id={id}
          className="input"
          inputMode="numeric"
          aria-label="Maximum"
          placeholder={kind.placeholder}
          value={String(a.max ?? "")}
          onChange={(e) => set({ max: Number(e.target.value.replace(/\D/g, "")) })}
        />
      );
    case "length":
      return (
        <div className="inline-pair">
          <input
            className="input"
            inputMode="numeric"
            aria-label="At least"
            placeholder="Min"
            value={String(a.min ?? "")}
            onChange={(e) => set({ min: e.target.value ? Number(e.target.value) : undefined })}
          />
          <input
            className="input"
            inputMode="numeric"
            aria-label="At most"
            placeholder="Max"
            value={String(a.max ?? "")}
            onChange={(e) => set({ max: e.target.value ? Number(e.target.value) : undefined })}
          />
        </div>
      );
    case "schema":
      return (
        <JsonInput
          id={id}
          label="JSON Schema"
          value={a.schema}
          onChange={(schema) => set({ schema })}
        />
      );
    case "toolArgs":
      return (
        <div className="inline-stack">
          <input
            className="input data"
            aria-label="Tool name"
            placeholder="issue_refund"
            value={String(a.name ?? "")}
            onChange={(e) => set({ name: e.target.value })}
          />
          <JsonInput
            id={id}
            label="Arguments that must be present"
            value={a.arguments}
            onChange={(args) => set({ arguments: args })}
          />
        </div>
      );
    case "http":
      return <HttpScorerInput id={id} assertion={a} placeholder={kind.placeholder} set={set} />;
    case "template":
      return <TemplateInput id={id} assertion={a} set={set} />;
    default:
      return null;
  }
}

function ListInput({
  id,
  label,
  placeholder,
  value,
  onChange,
}: {
  id: string;
  label: string;
  placeholder: string | undefined;
  value: string[];
  onChange: (next: string[]) => void;
}) {
  const [text, setText] = useState(value.join(", "));
  return (
    <input
      id={id}
      className="input"
      aria-label={label}
      placeholder={placeholder}
      value={text}
      onChange={(e) => {
        setText(e.target.value);
        onChange(list(e.target.value));
      }}
    />
  );
}

/** Raw JSON for the two kinds that take a structure. Keeps the last valid value while the text is mid-edit. */
function JsonInput({
  id,
  label,
  value,
  onChange,
}: {
  id: string;
  label: string;
  value: unknown;
  onChange: (v: unknown) => void;
}) {
  const [text, setText] = useState(() => JSON.stringify(value ?? {}, null, 2));
  const [isInvalid, setInvalid] = useState(false);
  return (
    <div className="field">
      <textarea
        id={id}
        className="textarea data"
        rows={4}
        aria-label={label}
        aria-invalid={isInvalid || undefined}
        value={text}
        onChange={(e) => {
          setText(e.target.value);
          try {
            onChange(JSON.parse(e.target.value));
            setInvalid(false);
          } catch {
            setInvalid(true);
          }
        }}
      />
      {isInvalid ? (
        <span className="field-error">Not valid JSON yet. The last valid version is kept.</span>
      ) : null}
    </div>
  );
}

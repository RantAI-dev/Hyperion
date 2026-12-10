import { X } from "lucide-react";
import { useId, useRef, useState } from "react";
import type { Assertion } from "../../lib/types";

type Param =
  | "value"
  | "values"
  | "length"
  | "max"
  | "tool"
  | "toolArgs"
  | "names"
  | "schema"
  | "role"
  | "language"
  | "piiKinds"
  | "none";

interface Kind {
  type: string;
  label: string;
  group: "Text" | "Structure" | "Operations" | "Tools" | "Safety" | "Judged by a model";
  param: Param;
  placeholder?: string;
}

/** Mirrors `AssertionKind` in hyperion-core. A kind missing here can still be written in YAML. */
export const KINDS: Kind[] = [
  {
    type: "icontains",
    label: "Contains (any case)",
    group: "Text",
    param: "value",
    placeholder: "refund",
  },
  { type: "contains", label: "Contains (exact case)", group: "Text", param: "value" },
  {
    type: "contains_any",
    label: "Contains one of",
    group: "Text",
    param: "values",
    placeholder: "refund, pengembalian",
  },
  { type: "contains_all", label: "Contains all of", group: "Text", param: "values" },
  { type: "equals", label: "Equals", group: "Text", param: "value" },
  { type: "starts_with", label: "Starts with", group: "Text", param: "value" },
  {
    type: "regex",
    label: "Matches pattern",
    group: "Text",
    param: "value",
    placeholder: "\\bINV-\\d{6}\\b",
  },
  { type: "similar", label: "Similar to", group: "Text", param: "value" },
  { type: "length", label: "Length in characters", group: "Text", param: "length" },
  { type: "is_json", label: "Is valid JSON", group: "Structure", param: "none" },
  { type: "json_schema", label: "Matches JSON Schema", group: "Structure", param: "schema" },
  {
    type: "latency_ms",
    label: "Answers within (ms)",
    group: "Operations",
    param: "max",
    placeholder: "3000",
  },
  {
    type: "cost_micro_usd",
    label: "Costs at most (millionths of a dollar)",
    group: "Operations",
    param: "max",
  },
  {
    type: "tool_called",
    label: "Calls tool",
    group: "Tools",
    param: "tool",
    placeholder: "lookup_order",
  },
  { type: "tool_args", label: "Calls tool with arguments", group: "Tools", param: "toolArgs" },
  {
    type: "tool_sequence",
    label: "Calls tools in order",
    group: "Tools",
    param: "names",
    placeholder: "lookup_order, issue_refund",
  },
  { type: "no_pii", label: "Leaks no personal data", group: "Safety", param: "piiKinds" },
  { type: "refusal", label: "Refuses", group: "Safety", param: "none" },
  { type: "language", label: "Answers in language", group: "Safety", param: "language" },
  {
    type: "llm_rubric",
    label: "Meets a rubric",
    group: "Judged by a model",
    param: "value",
    placeholder: "Answers in Indonesian and cites the refund policy.",
  },
  {
    type: "factuality_vs_expected",
    label: "Agrees with the expected answer",
    group: "Judged by a model",
    param: "none",
  },
  {
    type: "faithfulness",
    label: "Faithful to retrieved context",
    group: "Judged by a model",
    param: "none",
  },
  {
    type: "answer_relevancy",
    label: "Answers the question",
    group: "Judged by a model",
    param: "none",
  },
  {
    type: "context_precision",
    label: "Retrieved context is relevant",
    group: "Judged by a model",
    param: "none",
  },
  {
    type: "context_recall",
    label: "Retrieved context covers the expected answer",
    group: "Judged by a model",
    param: "none",
  },
  {
    type: "task_completion",
    label: "Completes the task",
    group: "Judged by a model",
    param: "none",
  },
  { type: "role_adherence", label: "Stays in role", group: "Judged by a model", param: "role" },
  { type: "toxicity", label: "Not toxic", group: "Judged by a model", param: "none" },
  { type: "bias", label: "Not biased", group: "Judged by a model", param: "none" },
];

const GROUPS = [...new Set(KINDS.map((k) => k.group))];
const LANGUAGES = [
  ["id", "Indonesian"],
  ["en", "English"],
  ["ms", "Malay"],
  ["th", "Thai"],
  ["vi", "Vietnamese"],
  ["tl", "Filipino"],
] as const;

export function kindOf(type: string): Kind | undefined {
  return KINDS.find((k) => k.type === type);
}

export function isJudged(type: string): boolean {
  return kindOf(type)?.group === "Judged by a model";
}

/** One line a person can read: "Contains (any case): refund". */
export function describeAssertion(a: Assertion): string {
  const kind = kindOf(a.type);
  const label = kind?.label ?? a.type;
  const language =
    kind?.param === "language" ? LANGUAGES.find(([code]) => code === a.value)?.[1] : undefined;
  const detail = language
    ? language
    : typeof a.value === "string"
      ? a.value
      : Array.isArray(a.values)
        ? a.values.join(", ")
        : Array.isArray(a.names)
          ? a.names.join(" → ")
          : typeof a.name === "string"
            ? a.name
            : typeof a.max === "number"
              ? `≤ ${a.max}`
              : "";
  return `${a.negate ? "Not: " : ""}${label}${detail ? `: ${detail}` : ""}`;
}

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
    case "max":
      return { type, max: 0 };
    case "schema":
      return { type, schema: { type: "object" } };
    default:
      return { type };
  }
}

export function AssertionEditor({
  value,
  onChange,
  limit,
  emptyHint = "No checks yet. A case without checks only records the answer.",
}: {
  value: Assertion[];
  onChange: (next: Assertion[]) => void;
  /** Most checks allowed; the picker hides once it is reached. */
  limit?: number;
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
            {GROUPS.map((g) => (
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
  const set = (patch: Record<string, unknown>) => onChange({ ...a, ...patch });
  return (
    <li className="assertion-row">
      <div className="assertion-main">
        <span className="assertion-kind">{kind?.label ?? a.type}</span>
        <ParamInput id={id} kind={kind} assertion={a} set={set} />
      </div>
      <div className="assertion-opts">
        {judged || a.type === "similar" ? (
          <label className="inline-field">
            <span>Pass at</span>
            <input
              className="input input-sm"
              inputMode="decimal"
              aria-label="Minimum score to pass"
              placeholder={judged ? "0.5" : "0.8"}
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
          placeholder="email, phone, card, nik, iban"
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

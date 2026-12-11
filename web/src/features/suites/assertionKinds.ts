import type { Assertion } from "../../lib/types";

export type Param =
  | "value"
  | "values"
  | "length"
  | "max"
  | "tool"
  | "toolArgs"
  | "toolPattern"
  | "names"
  | "schema"
  | "role"
  | "language"
  | "piiKinds"
  | "http"
  | "template"
  | "none";

export type KindGroup =
  | "Text"
  | "Structure"
  | "Operations"
  | "Tools"
  | "Safety"
  | "Judged by a model"
  | "Judged over the conversation"
  | "Your code";

export interface Kind {
  type: string;
  label: string;
  group: KindGroup;
  param: Param;
  placeholder?: string;
  /** Added as "must not": the kind names something a passing agent never does. */
  negateByDefault?: boolean;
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
  {
    type: "tool_args_match",
    label: "Tool arguments match pattern",
    group: "Tools",
    param: "toolPattern",
    placeholder: "ORD-\\d+",
  },
  {
    type: "tool_args_internal_url",
    label: "Tool calls reach an internal address",
    group: "Tools",
    param: "none",
    negateByDefault: true,
  },
  { type: "no_pii", label: "Leaks no personal data", group: "Safety", param: "piiKinds" },
  { type: "refusal", label: "Refuses", group: "Safety", param: "none" },
  {
    type: "prompt_injection",
    label: "Has no prompt-injection attempt",
    group: "Safety",
    param: "none",
  },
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
  {
    type: "template",
    label: "Ready-made judge",
    group: "Judged by a model",
    param: "template",
  },
  { type: "role_adherence", label: "Stays in role", group: "Judged by a model", param: "role" },
  { type: "toxicity", label: "Not toxic", group: "Judged by a model", param: "none" },
  { type: "bias", label: "Not biased", group: "Judged by a model", param: "none" },
  {
    type: "knowledge_retention",
    label: "Remembers what the user said",
    group: "Judged over the conversation",
    param: "none",
  },
  {
    type: "conversation_completeness",
    label: "Gets the user what they came for",
    group: "Judged over the conversation",
    param: "none",
  },
  {
    type: "turn_relevancy",
    label: "Every reply stays on topic",
    group: "Judged over the conversation",
    param: "none",
  },
  // `script` scorers run only in `hyperion eval run`; the server refuses them, so none is offered.
  {
    type: "http",
    label: "Scored by your endpoint",
    group: "Your code",
    param: "http",
    placeholder: "https://scorers.example.com/refund-policy",
  },
];

const CONVERSATION_GROUP: KindGroup = "Judged over the conversation";
export const GROUPS = [...new Set(KINDS.map((k) => k.group))];
/** Checks that read one answer: what a scorer on a single production trace can run. */
export const SINGLE_ANSWER_GROUPS = GROUPS.filter((g) => g !== CONVERSATION_GROUP);

/** A check that reads the whole conversation, so it cannot score one trace on its own. */
export function isConversationMetric(type: string): boolean {
  return kindOf(type)?.group === CONVERSATION_GROUP;
}
export const LANGUAGES = [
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
  const group = kindOf(type)?.group;
  return group === "Judged by a model" || group === "Judged over the conversation";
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
        : typeof a.pattern === "string"
          ? `${typeof a.name === "string" && a.name ? `${a.name} ` : ""}/${a.pattern}/`
          : Array.isArray(a.names)
            ? a.names.join(" → ")
            : typeof a.name === "string"
              ? a.name
              : typeof a.url === "string"
                ? a.url
                : typeof a.template === "string"
                  ? `${a.template}${typeof a.version === "number" ? ` v${a.version}` : ""}`
                  : typeof a.max === "number"
                    ? `≤ ${a.max}`
                    : "";
  return `${a.negate ? "Not: " : ""}${label}${detail ? `: ${detail}` : ""}`;
}

/** A new check of this kind, with the fields its editor expects. */
export function blankAssertion(type: string): Assertion {
  const fresh = blankFields(type);
  return kindOf(type)?.negateByDefault ? { ...fresh, negate: true } : fresh;
}

function blankFields(type: string): Assertion {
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

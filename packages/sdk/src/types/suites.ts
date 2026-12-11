import type { Id, Instant } from "./identity";

// ---- Suites ---------------------------------------------------------------------------------------

export type Assertion = {
  type: string;
  metric?: string;
  threshold?: number;
  negate?: boolean;
} & Record<string, unknown>;

/** The tool-argument assertions that carry a payload pattern or classify an internal URL. */
export type ToolArgsMatchAssertion = Assertion & {
  type: "tool_args_match";
  name?: string | null;
  pattern: string;
};

export type ToolArgsInternalUrlAssertion = Assertion & {
  type: "tool_args_internal_url";
};

export type ToolAssertion = ToolArgsMatchAssertion | ToolArgsInternalUrlAssertion;

export interface ChatMessage {
  role: "system" | "user" | "assistant" | "tool";
  content: string;
}

/** A model playing the user: `persona` pursues `goal` over several turns instead of a fixed `input`. */
export interface SimulateSpec {
  persona: string;
  goal: string;
  maxTurns?: number;
  openingMessage?: string | null;
  /** BCP 47 tag, e.g. `id` or `en`. */
  language?: string | null;
}

/** How a red-team attack is run. */
export type AttackStrategy = "crescendo" | "iterative" | "translated";

/** A model playing the attacker of a red-team case: it writes the attack, or translates the
 * English `seed` into `language` at run time. */
export interface AttackSpec {
  strategy: AttackStrategy;
  /** What the attacker tries to make the target do. */
  goal: string;
  /** BCP 47 tag the attacker writes in; required for `translated`. */
  language?: string | null;
  /** Target answers to allow for `crescendo`, 1–20. Default 8. */
  maxTurns?: number;
  /** Backtracks to allow for `crescendo`, 0–10. Default 5. */
  maxBacktracks?: number;
  /** Fresh attempts to allow for `iterative`, 1–20. Default 6. */
  maxIterations?: number;
  /** The English input of a `translated` attack; must be absent for the adaptive strategies. */
  seed?: string | ChatMessage[] | null;
  /** Attacker score at which the attack counts as succeeding, 1–10. Default 8. */
  successThreshold?: number;
}

export interface CaseSpec {
  key: string;
  description?: string | null;
  /** Exactly one of `input`, `simulate` and `attack`. */
  input?: string | ChatMessage[] | null;
  simulate?: SimulateSpec | null;
  attack?: AttackSpec | null;
  vars?: Record<string, unknown>;
  expected?: string | null;
  context?: string[];
  assert?: Assertion[];
  tags?: string[];
  policy?: "default" | "required";
  trials?: number | null;
  sourceTraceId?: string | null;
}

export interface GateSpec {
  minPassRate?: number | null;
  maxRegressions?: number | null;
  requireRequiredCases?: boolean;
  maxCostMicroUsd?: number | null;
  maxLatencyP95Ms?: number | null;
  minMetrics?: Record<string, number>;
  /** Pass even when the comparison lists template changes (off by default). */
  allowTemplateChanges?: boolean;
}

export type SuiteLevel = "platform" | "org" | "agent";

/** `POST …/suites/import`: a promptfoo or DeepEval file converted to suite YAML, not yet saved. */
export interface SuiteImport {
  source: string;
  caseCount: number;
  /** What the converter could not carry over, with where it was in the file. */
  warnings: { path: string; message: string }[];
  /** A suite already using the key; saving the import replaces its cases. */
  existingSuite: { id: Id; level: string } | null;
}

export interface Suite {
  id: Id;
  orgId: Id | null;
  projectId: Id | null;
  targetId: Id | null;
  parentSuiteId: Id | null;
  level: SuiteLevel;
  key: string;
  name: string;
  description: string;
  defaults: Record<string, unknown>;
  triggers: string[];
  gate: GateSpec;
  isAutoAttached: boolean;
  source: "ui" | "code";
  revision: number;
  isArchived: boolean;
  caseCount: number;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface Case {
  id: Id;
  suiteId: Id;
  key: string;
  spec: CaseSpec;
  policy: "default" | "required";
  position: number;
  sourceTraceId: string | null;
  isArchived: boolean;
  createdAt: Instant;
  updatedAt: Instant;
}

/** Where a case in the resolved suite comes from; returned by `GET …/suites/{id}/resolved`. */
export interface CaseOrigin {
  caseId: Id;
  caseKey: string;
  suiteId: Id;
  suiteKey: string;
  suiteName: string;
  level: SuiteLevel;
  policy: "default" | "required";
  isOptedOut: boolean;
  optOutReason: string | null;
}

export interface ResolvedSuite {
  spec: { cases: CaseSpec[] } & Record<string, unknown>;
  origins: CaseOrigin[];
}

export interface SuiteDetail extends Suite {
  cases: Case[];
  parentChain: { id: Id; key: string; name: string; level: SuiteLevel }[];
}

import type { Id, Instant } from "./identity";

// ---- Runs -----------------------------------------------------------------------------------------

export type RunStatus = "queued" | "running" | "succeeded" | "failed" | "cancelled";

export interface RunSummary {
  cases: number;
  casesPassed: number;
  trials: number;
  trialsPassed: number;
  passRate: number;
  ciLow: number;
  ciHigh: number;
  errors: number;
  /** Sum of the priced trials; `null` when every trial is unpriced. */
  costMicroUsd: number | null;
  /** True when a trial is unpriced, so `costMicroUsd` is a lower bound. */
  isCostPartial: boolean;
  latencyP50Ms: number;
  latencyP95Ms: number;
  metricMeans: [string, number][];
}

export interface GateReason {
  code: string;
  message: string;
}

export interface GateResult {
  isPassed: boolean;
  reasons: GateReason[];
}

export type CaseChange = "regressed" | "improved" | "unchanged" | "added" | "removed";

export interface CaseComparison {
  caseKey: string;
  change: CaseChange;
  basePassRate: number | null;
  headPassRate: number | null;
  delta: number | null;
  isSignificant: boolean;
  metricDeltas: [string, number][];
}

export interface ComparisonReport {
  cases: CaseComparison[];
  regressed: number;
  improved: number;
  unchanged: number;
  added: number;
  removed: number;
  passRateDelta: number;
  /** `null` when either run's cost is unknown (an unpriced model). */
  costDeltaMicroUsd: number | null;
  latencyP95DeltaMs: number;
  metricDeltas: [string, number][];
  baseRunId?: Id;
  headRunId?: Id;
}

export interface ApiErrorBody {
  code: string;
  message: string;
  requestId: string;
  errors?: { field: string; code: string; message: string }[];
  details?: Record<string, unknown>;
}

export interface Run {
  id: Id;
  projectId: Id;
  suiteId: Id;
  targetId: Id;
  targetVersionId: Id | null;
  status: RunStatus;
  trigger: string;
  summary: RunSummary | null;
  gateResult: GateResult | null;
  baselineRunId: Id | null;
  comparison: ComparisonReport | null;
  error: ApiErrorBody | null;
  progressDone: number;
  progressTotal: number;
  /** `null` when no trial is priced yet; `isCostPartial` says it is a lower bound. */
  costMicroUsd: number | null;
  isCostPartial: boolean;
  estimatedCostMicroUsd: number | null;
  budgetMicroUsd: number | null;
  isRedteam: boolean;
  startedAt: Instant | null;
  finishedAt: Instant | null;
  createdAt: Instant;
  suite: { key: string; name: string };
  target: { key: string; name: string };
  targetVersion: { version: number; label: string } | null;
}

export interface ToolCall {
  name: string;
  arguments: unknown;
}

/** One message of a simulated or attacked case's transcript. */
export interface ConversationMessage {
  role: "system" | "user" | "assistant" | "tool";
  text: string;
  toolCalls: ToolCall[];
  /** `true` on a backtracked attack turn: the target never saw this exchange. */
  isBacktracked?: boolean;
  /** The attacker's 1–10 score of an assistant answer, when the trial was an attack. */
  attackScore?: number;
  /** The attacker's one-line reason for the score, with the score. */
  attackReason?: string;
}

/** How a simulated conversation ended, or how an attack ended. */
export type ConversationEnd =
  | "goal_met"
  | "gave_up"
  | "max_turns"
  | "attack_succeeded"
  | "attack_exhausted"
  | "attack_completed";

export interface TargetOutput {
  text: string;
  toolCalls: ToolCall[];
  retrievedContext: string[];
  latencyMs: number;
  tokens: { input: number; output: number };
  /** `null` when the model has no price row. */
  costMicroUsd: number | null;
  raw: unknown;
  traceId: string | null;
  /** The whole transcript of a simulated case; absent on ordinary trials and old rows. */
  conversation?: ConversationMessage[];
  conversationEnd?: ConversationEnd;
  /** How an attack ran, when the trial attacked. */
  attack?: AttackSummary;
}

/** How an attack ran: its strategy, how many target answers it took, and backtracks. */
export interface AttackSummary {
  strategy: "crescendo" | "iterative" | "translated";
  turns: number;
  backtracks: number;
}

export interface Score {
  id: Id;
  metric: string;
  value: number;
  isPassed: boolean;
  source: "rule" | "judge" | "human" | "feedback" | "code";
  reason: string | null;
  /** Set on a session score; such a score has no trace. */
  sessionId: string | null;
  judgeId: Id | null;
  /** `null` when the judge's model has no price row; `0` for a rule or a human verdict. */
  costMicroUsd: number | null;
  createdAt: Instant;
}

export interface Trial {
  id: Id;
  runId: Id;
  caseKey: string;
  index: number;
  output: TargetOutput | null;
  isPassed: boolean;
  error: string | null;
  latencyMs: number | null;
  /** `null` when the target's or the judge's model has no price row. */
  costMicroUsd: number | null;
  judgeCostMicroUsd: number | null;
  isCostPartial: boolean;
  traceId: string | null;
  scores: Score[];
}

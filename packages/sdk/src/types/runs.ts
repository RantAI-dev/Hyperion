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
  costMicroUsd: number;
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
  costDeltaMicroUsd: number;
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
  costMicroUsd: number;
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

export interface TargetOutput {
  text: string;
  toolCalls: ToolCall[];
  retrievedContext: string[];
  latencyMs: number;
  tokens: { input: number; output: number };
  costMicroUsd: number;
  raw: unknown;
  traceId: string | null;
}

export interface Score {
  id: Id;
  metric: string;
  value: number;
  isPassed: boolean;
  source: "rule" | "judge" | "human" | "feedback";
  reason: string | null;
  judgeId: Id | null;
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
  costMicroUsd: number;
  judgeCostMicroUsd: number;
  traceId: string | null;
  scores: Score[];
}

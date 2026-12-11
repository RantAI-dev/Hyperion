import type { Id, Instant } from "./identity";
import type { Score } from "./runs";

// ---- Traces ---------------------------------------------------------------------------------------

export interface Trace {
  id: Id;
  traceId: string;
  sessionId: string | null;
  externalUserId: string | null;
  name: string;
  targetKey: string | null;
  targetVersion: number | null;
  environment: string | null;
  status: "ok" | "error";
  input: string | null;
  output: string | null;
  model: string | null;
  tokensInput: number;
  tokensOutput: number;
  /** `null` when no span could be priced; `isCostPartial` says the total is a lower bound. */
  costMicroUsd: number | null;
  isCostPartial: boolean;
  spanCount: number;
  tags: string[];
  metadata: Record<string, unknown>;
  runId: Id | null;
  startedAt: Instant;
  endedAt: Instant | null;
  durationMs: number | null;
}

export interface Span {
  spanId: string;
  parentSpanId: string | null;
  name: string;
  kind: string;
  operation: string | null;
  model: string | null;
  provider: string | null;
  status: "unset" | "ok" | "error";
  statusMessage: string | null;
  input: string | null;
  output: string | null;
  tokensInput: number;
  tokensOutput: number;
  /** `null` when the span's model has no price row. */
  costMicroUsd: number | null;
  /** The prompt this span sent, from `hyperion.prompt.key` and `hyperion.prompt.version`. */
  promptKey: string | null;
  promptVersion: number | null;
  attributes: Record<string, unknown>;
  events: unknown[];
  startedAt: Instant;
  endedAt: Instant | null;
  durationMs: number | null;
}

export interface Feedback {
  id: Id;
  traceId: string;
  value: 1 | -1;
  comment: string | null;
  externalUserId: string | null;
  caseId: Id | null;
  createdAt: Instant;
}

export interface TraceDetail extends Trace {
  spans: Span[];
  scores: Score[];
  feedback: Feedback[];
}

export interface SessionRow {
  sessionId: string;
  traceCount: number;
  firstAt: Instant;
  lastAt: Instant;
  externalUserId: string | null;
  /** Session-level online scores; `null` when the session has none. */
  scoreSummary: { count: number; passed: number } | null;
}

export interface SessionDetail {
  data: Trace[];
  nextCursor: string | null;
  scores: Score[];
}

// ---- End users ------------------------------------------------------------------------------------

export type UserSort = "last_seen" | "cost" | "traces" | "negative_feedback";

export interface EndUser {
  externalUserId: string;
  traceCount: number;
  sessionCount: number;
  errorCount: number;
  firstSeenAt: Instant | null;
  lastSeenAt: Instant | null;
  /** `null` when no trace in the window could be priced. */
  costMicroUsd: number | null;
  isCostPartial: boolean;
  tokensInput: number;
  tokensOutput: number;
  feedback: { positive: number; negative: number };
  scores: { count: number; passed: number };
}

export interface EndUserDetail extends EndUser {
  recentSessions: SessionRow[];
}

export interface UserListOptions {
  from?: string;
  to?: string;
  /** A prefix of the external user id. */
  q?: string;
  sort?: UserSort;
  limit?: number;
}

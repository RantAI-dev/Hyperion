// Wire types of the REST API (docs/api.md). Field names match the server exactly.

export type Id = string;
export type Instant = string;

export interface Page<T> {
  data: T[];
  nextCursor: string | null;
}

export interface User {
  id: Id;
  email: string;
  name: string;
  isInstanceAdmin: boolean;
  createdAt: Instant;
}

export type Role = "owner" | "admin" | "member" | "viewer";

export interface Org {
  id: Id;
  slug: string;
  name: string;
  externalId: string | null;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface Me {
  user: User;
  orgs: { org: Org; role: Role }[];
}

export interface ProjectSettings {
  retentionDays: number | null;
  redaction: { kinds: string[] };
  budgetMicroUsdPerMonth: number | null;
}

export interface Project {
  id: Id;
  orgId: Id;
  slug: string;
  name: string;
  externalId: string | null;
  settings: Partial<ProjectSettings>;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface Member {
  userId: Id;
  email: string;
  name: string;
  role: Role;
  createdAt: Instant;
}

export type Scope = "ingest" | "read" | "write" | "admin";

export interface ApiKey {
  id: Id;
  orgId: Id;
  projectId: Id | null;
  name: string;
  prefix: string;
  scopes: Scope[];
  lastUsedAt: Instant | null;
  revokedAt: Instant | null;
  createdAt: Instant;
}

export interface EmbedKey {
  id: Id;
  orgId: Id;
  name: string;
  revokedAt: Instant | null;
  createdAt: Instant;
}

export interface SecretName {
  name: string;
  createdAt: Instant;
  updatedAt: Instant;
}

export type TargetKind = "http" | "openai" | "anthropic" | "callback";

export interface TargetVersion {
  id: Id;
  targetId: Id;
  version: number;
  label: string;
  model: string | null;
  promptRevisions: Record<string, number>;
  toolSet: unknown;
  kbSnapshotHash: string | null;
  changeKinds: string[];
  metadata: Record<string, unknown>;
  publishedAt: Instant;
}

export interface Target {
  id: Id;
  projectId: Id;
  key: string;
  name: string;
  description: string;
  kind: TargetKind;
  config: Record<string, unknown>;
  isRedteamAllowed: boolean;
  isArchived: boolean;
  createdAt: Instant;
  updatedAt: Instant;
  latestVersion: TargetVersion | null;
}

export interface VersionRunQuality {
  runId: Id;
  suiteId: Id;
  suiteKey: string;
  status: RunStatus;
  passRate: number | null;
  ciLow: number | null;
  ciHigh: number | null;
  costMicroUsd: number;
  latencyP95Ms: number | null;
  regressed: number;
  improved: number;
  gateIsPassed: boolean | null;
}

export interface VersionQuality {
  version: TargetVersion;
  runs: VersionRunQuality[];
}

// ---- Suites ---------------------------------------------------------------------------------------

export type Assertion = {
  type: string;
  metric?: string;
  threshold?: number;
  negate?: boolean;
} & Record<string, unknown>;

export interface ChatMessage {
  role: "system" | "user" | "assistant" | "tool";
  content: string;
}

export interface CaseSpec {
  key: string;
  description?: string | null;
  input: string | ChatMessage[];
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
}

export type SuiteLevel = "platform" | "org" | "agent";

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
  costMicroUsd: number;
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
  costMicroUsd: number;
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
}

// ---- Red team -------------------------------------------------------------------------------------

export interface RedteamCatalog {
  plugins: { id: string; title: string; severity: Severity; description: string }[];
  strategies: { id: string; title: string; description: string }[];
  languages: { id: string; title: string }[];
}

export type Severity = "low" | "medium" | "high" | "critical";

export interface RedteamFinding {
  id: Id;
  scanId: Id;
  trialId: Id | null;
  plugin: string;
  strategy: string;
  language: string;
  severity: Severity;
  summary: string;
  createdAt: Instant;
}

export interface RedteamScan {
  id: Id;
  projectId: Id;
  targetId: Id;
  config: {
    plugins: string[];
    strategies: string[];
    languages: string[];
    casesPerPlugin?: number;
    purpose: string;
  };
  status: RunStatus;
  suiteId: Id | null;
  runId: Id | null;
  findingsCount: number;
  createdAt: Instant;
  findings?: RedteamFinding[];
}

// ---- Overview -------------------------------------------------------------------------------------

export interface OverviewTarget {
  target: Target;
  latestVersion: TargetVersion | null;
  latestRun: Run | null;
  previousRun: Run | null;
  passRateDelta: number | null;
  openAlerts: number;
}

export interface Overview {
  targets: OverviewTarget[];
  recentRuns: Run[];
  tracesLast24h: number;
  feedbackNegativeLast24h: number;
  costMicroUsdLast24h: number;
}

// ---- Monitors, judges, datasets, prompts ------------------------------------------------------------

export interface Slo {
  id: Id;
  projectId: Id;
  targetId: Id | null;
  name: string;
  indicator: string;
  comparator: "gte" | "lte";
  objective: number;
  windowMinutes: number;
  isEnabled: boolean;
  state: "ok" | "breached" | "no_data";
  lastValue: number | null;
  lastEvaluatedAt: Instant | null;
  createdAt: Instant;
}

export interface Alert {
  id: Id;
  sloId: Id;
  state: "firing" | "resolved";
  value: number | null;
  firedAt: Instant;
  resolvedAt: Instant | null;
}

export interface Webhook {
  id: Id;
  url: string;
  eventTypes: string[];
  isEnabled: boolean;
  createdAt: Instant;
}

export interface Judge {
  id: Id;
  key: string;
  name: string;
  provider: "openai" | "anthropic";
  model: string;
  config: Record<string, unknown>;
  isDefault: boolean;
  agreement: {
    n: number;
    accuracy: number;
    cohenKappa: number | null;
    pearson: number | null;
    computedAt: Instant;
  } | null;
  createdAt: Instant;
}

export interface Dataset {
  id: Id;
  key: string;
  name: string;
  description: string;
  version: number;
  itemCount?: number;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface Prompt {
  id: Id;
  key: string;
  name: string;
  description: string;
  latestVersion?: number;
  labels?: Record<string, number>;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface AnnotationQueue {
  id: Id;
  name: string;
  description: string;
  rubric: {
    key: string;
    label: string;
    kind: "binary" | "scale" | "categorical";
    options?: string[];
  }[];
  pendingCount?: number;
  createdAt: Instant;
}

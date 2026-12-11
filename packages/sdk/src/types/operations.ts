import type { Id, Instant } from "./identity";
import type { Run } from "./runs";
import type { Assertion, ChatMessage } from "./suites";
import type { Target, TargetVersion } from "./targets";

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
  costMicroUsdLast24h: number | null;
  isCostPartialLast24h: boolean;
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
  /** True when `lastValue` is a lower bound: the cost mean counts priced traces only. */
  isValuePartial: boolean;
  lastEvaluatedAt: Instant | null;
  createdAt: Instant;
}

export interface Alert {
  id: Id;
  sloId: Id;
  state: "firing" | "resolved";
  value: number | null;
  /** True when `value` is a lower bound: the cost mean counts priced traces only. */
  isValuePartial: boolean;
  firedAt: Instant;
  resolvedAt: Instant | null;
  slo: { id: Id; name: string };
}

/** Scores a sampled share of finished production traces with one check. */
/** What one score covers: a single trace, or a whole conversation once it has gone quiet. */
export type EvaluatorScope = "trace" | "session";

export interface OnlineEvaluator {
  id: Id;
  projectId: Id;
  name: string;
  assertion: Assertion;
  scope: EvaluatorScope;
  /** Minutes a conversation must be quiet before a session evaluator scores it; 5 to 1440. */
  sessionIdleMinutes: number;
  /** Share of matching traces scored, 0 to 1. */
  sampleRate: number;
  /** Every key present must match the trace; `{}` matches all traces. */
  filter: OnlineEvaluatorFilter;
  /** Judge for a judged check; `null` uses the project's default judge. */
  judgeId: Id | null;
  isEnabled: boolean;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface OnlineEvaluatorFilter {
  targetKey?: string;
  environment?: string;
  /** The trace must carry every one of these tags. */
  tags?: string[];
}

export interface Webhook {
  id: Id;
  url: string;
  eventTypes: string[];
  isEnabled: boolean;
  createdAt: Instant;
}

/** A project's Slack incoming webhook or PagerDuty routing key. The destination is a secret: the
 *  API shows `hint` (host and last four characters) and returns the URL or key never. */
export interface AlertChannel {
  id: Id;
  projectId: Id;
  kind: "slack" | "pagerduty";
  name: string;
  /** The host and last four characters of a Slack URL, or the last four of a routing key. */
  hint: string;
  /** The PagerDuty Events API region; `null` for Slack. */
  region: "us" | "eu" | null;
  eventTypes: AlertChannelEvent[];
  isEnabled: boolean;
  lastDeliveryAt: Instant | null;
  lastDeliveryStatus: "succeeded" | "failed" | null;
  /** Fixed text describing the last failure, never the provider's body. */
  lastDeliveryError: string | null;
  createdAt: Instant;
  updatedAt: Instant;
}

/** A completed run or a piece of feedback is not an incident, so PagerDuty is offered only these. */
export type AlertChannelEvent =
  | "run.completed"
  | "run.regressed"
  | "slo.breached"
  | "slo.recovered"
  | "redteam.finding_found"
  | "feedback.received";

/** Whether a synchronous test message reached the provider, and the status it answered with. */
export interface AlertChannelTest {
  isAccepted: boolean;
  statusCode: number;
}

export type TraceExportSchedule = "hourly" | "daily";

/** One S3-compatible bucket a project exports its stored traces and spans to. */
export interface TraceExportDestination {
  id: Id;
  projectId: Id;
  endpoint: string;
  region: string;
  bucket: string;
  prefix: string;
  /** The access key id's last four characters, as `"…WXYZ"`; never the full key. */
  credentialHint: string;
  pathStyle: boolean;
  schedule: TraceExportSchedule;
  isEnabled: boolean;
  /** Start of the next window the worker will export. */
  watermark: Instant;
  lastExportedAt: Instant | null;
  /** A short fixed sentence set when the queue gave up; `null` after a success. */
  lastError: string | null;
  createdAt: Instant;
  updatedAt: Instant;
}

/** The credentials are write-only: the API never returns them. */
export interface NewTraceExportDestination {
  endpoint: string;
  region: string;
  bucket: string;
  prefix?: string;
  accessKeyId: string;
  secretAccessKey: string;
  pathStyle?: boolean;
  schedule: TraceExportSchedule;
  isEnabled?: boolean;
}

/** A partial change. Send both credentials together, or neither to keep the stored pair. */
export interface TraceExportDestinationPatch {
  endpoint?: string;
  region?: string;
  bucket?: string;
  prefix?: string;
  accessKeyId?: string;
  secretAccessKey?: string;
  pathStyle?: boolean;
  schedule?: TraceExportSchedule;
  isEnabled?: boolean;
}

/** The result of the test write; `status` is the storage provider's HTTP status. */
export interface TraceExportTestResult {
  isOk: boolean;
  status: number;
}

/** A judge's settings: a secret is named, never carried. */
export interface JudgeConfig {
  baseUrl?: string;
  apiKeySecret?: string;
  temperature?: number;
}

export interface Judge {
  id: Id;
  key: string;
  name: string;
  provider: "openai" | "anthropic";
  model: string;
  config: JudgeConfig;
  isDefault: boolean;
  agreement:
    | (AgreementStats & {
        /** Per installed template, keyed `"key@version"`; hand-made items count only above. */
        byTemplate?: Record<
          string,
          AgreementStats & { byLanguage: Record<string, AgreementStats> }
        >;
        computedAt: Instant;
      })
    | null;
  createdAt: Instant;
}

/** How often a judge's pass or fail (at 0.5) matched the people who labelled the same items. */
export interface AgreementStats {
  n: number;
  accuracy: number;
  cohenKappa: number | null;
  pearson: number | null;
}

// ---- Judge templates ------------------------------------------------------------------------------

export type TemplateNeed = "input" | "output" | "context" | "expected" | "tool_calls";

/** Text a template ships in both languages it supports. */
export interface Localized {
  en: string;
  id: string;
}

/** One ready-made judge, one version, as the catalogue lists it. */
export interface JudgeTemplate {
  key: string;
  version: number;
  name: Localized;
  description: Localized;
  needs: TemplateNeed[];
  /** The judge kind it runs: `llm_rubric` for the rubrics written for Hyperion. */
  kind: string;
  threshold: number;
  languages: string[];
  calibrationSize: { en: number; id: number };
}

/** A calibration example a careful person scored. */
export interface TemplateExample {
  language: string;
  input: string;
  output: string;
  context: string[];
  expected: string | null;
  toolCalls: { name: string; arguments: unknown }[];
  /** The person's score, 0 to 1. */
  human: number;
  why: string;
}

export interface JudgeTemplateDetail {
  key: string;
  version: number;
  name: Localized;
  description: Localized;
  needs: TemplateNeed[];
  assertion: { type: string; rubric?: Localized };
  threshold: number;
  calibration: TemplateExample[];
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

export interface DatasetItem {
  id: Id;
  input: string | ChatMessage[];
  expected: string | null;
  context: string[];
  metadata: Record<string, unknown>;
  sourceTraceId: string | null;
  createdAt: Instant;
}

/** A dataset with one page of its items (500 at most); `nextCursor` fetches the next page. */
export interface DatasetDetail extends Dataset {
  items: DatasetItem[];
  nextCursor: string | null;
}

/** One answer a person scored, used to measure how often a judge agrees with people. */
export interface JudgeCalibrationItem {
  id: Id;
  judgeId: Id;
  assertion: Record<string, unknown>;
  input: string;
  output: string;
  context: string[];
  expected: string | null;
  humanValue: number;
  judgeValue: number | null;
  judgeReason: string | null;
  createdAt: Instant;
}

export interface PromptVersion {
  id: Id;
  version: number;
  template: string | ChatMessage[];
  /** The `{{ name }}` variables the template interpolates. */
  variables: string[];
  model: string | null;
  params: Record<string, unknown>;
  note: string;
  createdAt: Instant;
}

export interface PromptDetail extends Prompt {
  versions: PromptVersion[];
}

/** One move of a prompt label; moving a label back to an older version is how a prompt rolls back. */
export interface PromptLabelEvent {
  label: string;
  /** `null` when the label was removed. */
  version: number | null;
  /** `null` when the label was new. */
  previousVersion: number | null;
  actor: { kind: "user" | "api_key"; id: Id; name: string };
  createdAt: Instant;
}

export interface AnnotationItem {
  id: Id;
  queueId: Id;
  traceId: string | null;
  trialId: Id | null;
  input: string | null;
  output: string | null;
  expected: string | null;
  reason: string;
  createdAt: Instant;
}

// ---- Instance administration ---------------------------------------------------------------------

/** One row of the instance's price list; a model takes the row with the longest matching prefix. */
export interface ModelPrice {
  provider: string;
  modelPrefix: string;
  inputMicroUsdPerMtok: number;
  outputMicroUsdPerMtok: number;
}

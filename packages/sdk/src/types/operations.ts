import type { Id, Instant } from "./identity";
import type { Run } from "./runs";
import type { ChatMessage } from "./suites";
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
  slo: { id: Id; name: string };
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
  model: string | null;
  params: Record<string, unknown>;
  note: string;
  createdAt: Instant;
}

export interface PromptDetail extends Prompt {
  versions: PromptVersion[];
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

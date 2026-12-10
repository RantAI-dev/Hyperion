// The subset of the REST shapes (docs/api.md) the components read. Fields they do not use are left
// out on purpose, so a server change to them cannot break an embed.

export interface TargetVersion {
  id: string;
  version: number;
  label: string;
  changeKinds: string[];
  publishedAt: string;
}

export interface Target {
  id: string;
  key: string;
  name: string;
  description: string;
  latestVersion: TargetVersion | null;
}

export interface VersionRunQuality {
  runId: string;
  suiteKey: string;
  status: string;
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

export type CaseChange = "regressed" | "improved" | "unchanged" | "added" | "removed";

export interface CaseComparison {
  caseKey: string;
  change: CaseChange;
  basePassRate: number | null;
  headPassRate: number | null;
  delta: number | null;
  isSignificant: boolean;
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
}

export interface Run {
  id: string;
  status: "queued" | "running" | "succeeded" | "failed" | "cancelled";
  summary: { passRate: number; ciLow: number; ciHigh: number } | null;
  gateResult: { isPassed: boolean; reasons: { code: string; message: string }[] } | null;
  comparison: ComparisonReport | null;
  suite: { key: string; name: string };
  target: { key: string; name: string };
  targetVersion: { version: number; label: string } | null;
  finishedAt: string | null;
}

export interface Span {
  spanId: string;
  parentSpanId: string | null;
  name: string;
  operation: string | null;
  status: "unset" | "ok" | "error";
  input: string | null;
  output: string | null;
  startedAt: string;
  durationMs: number | null;
}

export interface Trace {
  traceId: string;
  name: string;
  input: string | null;
  output: string | null;
  durationMs: number | null;
  startedAt: string;
  spans: Span[];
}

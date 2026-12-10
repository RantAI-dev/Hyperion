import type { Id, Instant } from "./identity";
import type { RunStatus } from "./runs";

// ---- Agents (targets) and versions ----------------------------------------------------------------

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
  costMicroUsd: number | null;
  isCostPartial: boolean;
  latencyP95Ms: number | null;
  regressed: number;
  improved: number;
  gateIsPassed: boolean | null;
}

export interface VersionQuality {
  version: TargetVersion;
  runs: VersionRunQuality[];
}

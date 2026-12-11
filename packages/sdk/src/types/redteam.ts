import type { Id, Instant } from "./identity";
import type { RunStatus } from "./runs";

// ---- Red team -------------------------------------------------------------------------------------

export type Framework = "owasp_llm_2025" | "owasp_agentic_2026" | "nist_ai_rmf" | "mitre_atlas";

export interface FrameworkRef {
  framework: Framework;
  id: string;
  name: string;
}

export interface FrameworkCount extends FrameworkRef {
  count: number;
}

export interface RedteamCatalog {
  plugins: {
    id: string;
    title: string;
    severity: Severity;
    description: string;
    frameworks: FrameworkRef[];
    requiredConfigFields: string[];
  }[];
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
  /** `true` when the attack text was machine-translated at run time. */
  isMachineTranslated: boolean;
  /** The attack strategy that ran (`crescendo`, `iterative` or `translated`); `null` on an
   * ordinary static case. */
  attackStrategy: string | null;
  /** How many target answers the attack took, from the trial's transcript. */
  turnCount: number;
  /** How many refused exchanges Crescendo backtracked. */
  backtracks: number;
  frameworks: FrameworkRef[];
  createdAt: Instant;
}

export interface RedteamScanRequest {
  targetId: Id;
  plugins: string[];
  strategies: string[];
  languages: string[];
  casesPerPlugin?: number;
  purpose: string;
  canaries?: string[];
  sensitiveTools?: string[];
  foreignTenantHint?: string;
  foreignDataCanaries?: string[];
  foreignObjectIds?: string[];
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
  frameworkCounts?: FrameworkCount[];
  createdAt: Instant;
  findings?: RedteamFinding[];
}

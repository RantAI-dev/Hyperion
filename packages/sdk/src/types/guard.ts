import type { Id, Instant } from "./identity";
import type { Assertion } from "./suites";

// ---- Guard ----------------------------------------------------------------------------------------

/** Where a policy runs: on the user's message before the agent, or on the agent's answer after. */
export type GuardStage = "input" | "output";

export interface GuardPolicy {
  id: Id;
  projectId: Id;
  key: string;
  name: string;
  stage: GuardStage;
  /** Rule checks only; a judged check would put a model call on the hot path. */
  checks: Assertion[];
  redactKinds: string[];
  onFail: "block" | "flag";
  isEnabled: boolean;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface GuardViolation {
  metric: string;
  reason: string;
}

export interface GuardDecision {
  decision: "allow" | "block" | "flag";
  /** The text with the policy's redaction applied, whatever the decision. */
  text: string;
  violations: GuardViolation[];
  latencyMs: number;
}

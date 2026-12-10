import type { Id, Instant } from "./identity";
import type { Assertion } from "./suites";

// ---- Guard ----------------------------------------------------------------------------------------

/** A runtime check policy a host product calls inline, before or after its agent answers. */
export interface GuardPolicy {
  id: Id;
  projectId: Id;
  /** Lower kebab-case, unique per project; the host names it in `guard(policyKey, text)`. */
  key: string;
  name: string;
  /** `input` before the agent runs, `output` before its answer reaches the user. */
  stage: "input" | "output";
  /** One to twenty rule assertions; a judged check is refused by the API. */
  checks: Assertion[];
  /** PII kinds redacted from the text the decision returns. */
  redactKinds: string[];
  /** What a failed check does to the traffic. */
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
  /** The input text with the policy's `redactKinds` applied. */
  text: string;
  violations: GuardViolation[];
  latencyMs: number;
}

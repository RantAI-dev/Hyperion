import { PII_KINDS } from "../../lib/pii";
import type { GuardDecision, GuardPolicy } from "../../lib/types";

type GuardStage = GuardPolicy["stage"];

export const STAGES: readonly (readonly [stage: GuardStage, title: string, detail: string])[] = [
  [
    "input",
    "A user's message, before your agent",
    "Stop prompt injection and personal data before your agent or its model sees them.",
  ],
  [
    "output",
    "Your agent's answer, before the user",
    "Stop leaks, off-policy answers and the wrong language before a customer reads them.",
  ],
];

export const STAGE_SHORT: Record<GuardStage, string> = {
  input: "Before your agent",
  output: "Before the user",
};

/** "Email, NIK" from the kinds a policy redacts. */
export function redactPhrase(kinds: readonly string[]): string {
  if (kinds.length === 0) return "Nothing";
  return kinds.map((k) => PII_KINDS.find(([id]) => id === k)?.[2] ?? k).join(", ");
}

export const DECISION: Record<
  GuardDecision["decision"],
  { tone: "pass" | "fail" | "warn"; label: string; detail: string }
> = {
  allow: { tone: "pass", label: "Allowed", detail: "Every check passed." },
  block: {
    tone: "fail",
    label: "Blocked",
    detail: "Your product should not pass this text on.",
  },
  flag: {
    tone: "warn",
    label: "Flagged",
    detail: "The text goes through, marked so you can log or review it.",
  },
};

/** Guard decisions take well under a millisecond, so whole milliseconds would read "0 ms". */
export function latency(ms: number): string {
  if (ms < 1) return `${ms.toFixed(2)} ms`;
  if (ms < 10) return `${ms.toFixed(1)} ms`;
  return `${Math.round(ms)} ms`;
}

/** The text a policy is tried on gets this variable name in the snippet, so it reads as real code. */
export function textVariable(policy: Pick<GuardPolicy, "stage">): string {
  return policy.stage === "input" ? "message" : "answer";
}

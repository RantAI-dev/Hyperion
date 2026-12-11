import { truncate } from "../../lib/format";
import type { CaseSpec } from "../../lib/types";

/** How a case gives the agent its input: one message, a recorded conversation, or a model playing the user. */
export type InputKind = "text" | "messages" | "simulate";

export function inputKindOf(spec: CaseSpec | undefined): InputKind {
  if (spec?.simulate) return "simulate";
  return Array.isArray(spec?.input) ? "messages" : "text";
}

/** One line for the cases table. Every shape the API returns reads as something, never a crash. */
export function describeInput(spec: CaseSpec): string {
  if (spec.simulate) return `Simulated user: ${truncate(spec.simulate.goal, 80)}`;
  const input = spec.input;
  if (typeof input === "string") return truncate(input, 90);
  if (Array.isArray(input)) {
    const lastUser = [...input].reverse().find((m) => m.role === "user");
    return `${input.length} messages, last: ${truncate(lastUser?.content ?? "", 60)}`;
  }
  return "No input";
}

/** Bounds the server enforces on `simulate.maxTurns`. */
export const MAX_TURNS = { min: 1, max: 20, default: 6 } as const;

/** What to fix before the server would accept this simulated user, or null. */
export function simulateProblem(persona: string, goal: string, maxTurns: string): string | null {
  if (!persona.trim()) return "Describe who the simulated user is.";
  if (!goal.trim()) return "Say what the simulated user wants to get done.";
  if (maxTurns) {
    const n = Number(maxTurns);
    if (!Number.isInteger(n) || n < MAX_TURNS.min || n > MAX_TURNS.max) {
      return `Turn limit is a whole number from ${MAX_TURNS.min} to ${MAX_TURNS.max}.`;
    }
  }
  return null;
}

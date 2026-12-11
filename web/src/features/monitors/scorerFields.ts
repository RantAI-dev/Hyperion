import type { OnlineEvaluatorFilter } from "../../lib/types";

/** The conditions a trace must meet, each as a short phrase; empty means every trace. */
export function filterPhrases(filter: OnlineEvaluatorFilter): string[] {
  const parts: string[] = [];
  if (filter.targetKey) parts.push(`agent ${filter.targetKey}`);
  if (filter.environment) parts.push(`in ${filter.environment}`);
  if (filter.tags && filter.tags.length > 0) parts.push(`tagged ${filter.tags.join(", ")}`);
  return parts;
}

/** The sample as people type it: a percentage from 0 to 100, decimals allowed. */
export function rateOf(text: string): number | null {
  if (text.trim() === "") return null;
  const value = Number(text);
  return Number.isFinite(value) && value >= 0 && value <= 100 ? value / 100 : null;
}

/** The stored rate back as the percentage people typed, without float noise (0.07 → "7"). */
export function percentOf(rate: number): string {
  return String(Math.round(rate * 10_000) / 100);
}

export function splitTags(text: string): string[] {
  return text
    .split(",")
    .map((t) => t.trim())
    .filter(Boolean);
}

export const IDLE_MINUTES = { min: 5, max: 1440, default: 30 } as const;

/** The quiet period as typed: whole minutes from 5 to 1440 (a day), or `null`. */
export function idleMinutesOf(text: string): number | null {
  if (!/^\d+$/.test(text.trim())) return null;
  const value = Number(text);
  return value >= IDLE_MINUTES.min && value <= IDLE_MINUTES.max ? value : null;
}

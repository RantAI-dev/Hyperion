import type { UserSort } from "../../lib/types";

export const VIEWS = [
  ["traces", "Traces"],
  ["sessions", "Conversations"],
  ["users", "Users"],
] as const;
export type View = (typeof VIEWS)[number][0];

/** The tab a link asked for: `?view=sessions` or `?view=users`; anything else is the trace list. */
export function viewOf(search: Record<string, unknown>): View {
  return VIEWS.find(([id]) => id === search.view)?.[0] ?? "traces";
}

/** The end user a link narrowed the trace list to: `?user=…`. */
export function userFilter(search: Record<string, unknown>): string | undefined {
  return typeof search.user === "string" && search.user ? search.user : undefined;
}

export const USER_SORTS: readonly (readonly [UserSort, string])[] = [
  ["last_seen", "Most recent"],
  ["cost", "Highest cost"],
  ["traces", "Most traces"],
  ["negative_feedback", "Most thumbs down"],
];

/** The window choices; the API allows at most 90 days. */
export const WINDOW_DAYS = [7, 30, 90] as const;
export type WindowDays = (typeof WINDOW_DAYS)[number];

const DAY_MS = 86_400_000;

/**
 * The last `days` days ending at `now`, both ends sent: the server's own `to` would be a little later
 * than ours, and 90 days from our `from` would then be a window the API refuses as too wide.
 */
export function windowOf(days: WindowDays, now = Date.now()): { from: string; to: string } {
  return { from: new Date(now - days * DAY_MS).toISOString(), to: new Date(now).toISOString() };
}

/** `"3 of 4"`, or `null` when nothing was scored. */
export function checksPassed(scores: { count: number; passed: number } | null): string | null {
  return scores && scores.count > 0 ? `${scores.passed} of ${scores.count}` : null;
}

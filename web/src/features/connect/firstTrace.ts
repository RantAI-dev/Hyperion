import type { Trace } from "../../lib/types";

/**
 * The trace that arrived since the page opened, or `null`. `baseline` is the newest trace id seen
 * on the first load (`null` for an empty project); ids are time-ordered, so any other newest id is
 * a new arrival.
 */
export function firstArrival(baseline: string | null | undefined, newest: Trace | undefined) {
  if (baseline === undefined || !newest) return null;
  return newest.id !== baseline ? newest : null;
}

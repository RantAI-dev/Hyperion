import { ms, pct, usd } from "../../lib/format";

export interface Indicator {
  id: string;
  label: string;
  comparator: "gte" | "lte";
  /** Shown next to the objective input; the stored value is in these units. */
  unit: string;
  placeholder: string;
  format: (value: number | null) => string;
}

/** Mirrors the indicators in docs/api.md (Monitors). */
export const INDICATORS: Indicator[] = [
  {
    id: "error_rate",
    label: "Error rate",
    comparator: "lte",
    unit: "0 to 1",
    placeholder: "0.02",
    format: pct,
  },
  {
    id: "negative_feedback_rate",
    label: "Thumbs-down rate",
    comparator: "lte",
    unit: "0 to 1",
    placeholder: "0.1",
    format: pct,
  },
  {
    id: "latency_p95_ms",
    label: "p95 latency",
    comparator: "lte",
    unit: "ms",
    placeholder: "4000",
    format: ms,
  },
  {
    id: "cost_per_trace_micro_usd",
    label: "Cost per trace",
    comparator: "lte",
    unit: "millionths of a dollar",
    placeholder: "5000",
    format: usd,
  },
  {
    id: "online_pass_rate",
    label: "Production scoring pass rate",
    comparator: "gte",
    unit: "0 to 1",
    placeholder: "0.9",
    format: pct,
  },
];

export function indicatorOf(id: string): Indicator {
  const known = INDICATORS.find((i) => i.id === id);
  if (known) return known;
  // online_metric:<name> — the mean of one online score.
  const metric = id.startsWith("online_metric:") ? id.slice("online_metric:".length) : id;
  return {
    id,
    label: `Mean ${metric}`,
    comparator: "gte",
    unit: "0 to 1",
    placeholder: "0.8",
    format: (v) => (v === null ? "No data" : v.toFixed(2)),
  };
}

/** A measured value as a person reads it; a partial value left out unpriced traces, so it is a floor. */
export function indicatorValue(
  indicator: Indicator,
  value: number | null,
  isPartial: boolean,
): string {
  if (value === null) return indicator.format(null);
  return isPartial ? `at least ${indicator.format(value)}` : indicator.format(value);
}

import type { Severity } from "../../lib/types";

export const SEVERITY_LABEL: Record<Severity, string> = {
  critical: "Critical",
  high: "High",
  medium: "Medium",
  low: "Low",
};

/** Severity reuses the early-warning zones of the chart: critical, escalate, watch. */
const ZONE: Record<Severity, string> = {
  critical: "critical",
  high: "escalate",
  medium: "watch",
  low: "ok",
};

export function SeverityTag({ severity }: { severity: Severity }) {
  return (
    <span className="tag" data-zone={ZONE[severity]}>
      {SEVERITY_LABEL[severity]}
    </span>
  );
}

import { pct } from "../lib/format";

/**
 * A pass rate as the chart records it: the point and its 95% interval on a 0–100% scale. The
 * interval is the honest part; a single run's percentage means little without it.
 */
export function Interval({
  value,
  low,
  high,
  width = 88,
}: {
  value: number | null | undefined;
  low: number | null | undefined;
  high: number | null | undefined;
  width?: number;
}) {
  if (value === null || value === undefined) return <span className="faint">—</span>;
  const x = (v: number) => 2 + v * (width - 4);
  const hasCi = low !== null && low !== undefined && high !== null && high !== undefined;
  return (
    <span
      className="interval"
      title={hasCi ? `95% interval ${pct(low)} to ${pct(high)}` : undefined}
    >
      <span className="interval-value">{pct(value)}</span>
      <svg width={width} height="12" viewBox={`0 0 ${width} 12`} aria-hidden="true">
        <line x1="2" x2={width - 2} y1="6" y2="6" stroke="var(--grid)" strokeWidth="1" />
        {hasCi ? (
          <line
            x1={x(low)}
            x2={x(high)}
            y1="6"
            y2="6"
            stroke="var(--blue)"
            strokeWidth="2"
            strokeLinecap="round"
          />
        ) : null}
        <circle
          cx={x(value)}
          cy="6"
          r="3.2"
          fill="var(--blue)"
          stroke="var(--paper-raised)"
          strokeWidth="1.2"
        />
      </svg>
    </span>
  );
}

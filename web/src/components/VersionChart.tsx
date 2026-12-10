import { useEffect, useRef, useState } from "react";
import { ago, cost, ms, pct, pp } from "../lib/format";

/** One observation column: a published version and the run that measured it. */
export interface ChartColumn {
  id: string;
  version: number;
  label: string;
  publishedAt: string;
  changeKinds: string[];
  passRate: number | null;
  ciLow: number | null;
  ciHigh: number | null;
  costMicroUsd: number | null;
  isCostPartial: boolean;
  latencyP95Ms: number | null;
  regressed: number;
  isRunning: boolean;
}

// Columns stretch to fill the chart, but stay narrow enough to read as time columns and wide
// enough for "$1.18" and "9 hours ago"; past that the chart scrolls, newest version in view.
const COL_MIN = 76;
const COL_MAX = 132;
const PLOT_H = 168;
const PAD_TOP = 10;
const PAD_BOTTOM = 10;
const AXIS = 76;

/**
 * The agent's observation chart: one column per published version, oldest left, newest right,
 * like the time columns of a ward chart. Pass rate is plotted as an ink dot with its 95% interval
 * as a whisker; the early-warning bands behind it come from the gate's minimum pass rate. A version
 * that got worse is plotted in red ink and its delta is written under it.
 */
export function VersionChart({
  columns,
  threshold,
  selectedId,
  onSelect,
}: {
  columns: ChartColumn[];
  threshold: number | null;
  selectedId?: string | null;
  onSelect?: (id: string) => void;
}) {
  const scroller = useRef<HTMLDivElement>(null);
  const [available, setAvailable] = useState(0);
  useEffect(() => {
    const el = scroller.current;
    if (!el) return;
    el.scrollLeft = el.scrollWidth;
    const observer = new ResizeObserver(([entry]) => {
      if (entry) setAvailable(entry.contentRect.width);
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);

  const col = Math.min(
    COL_MAX,
    Math.max(COL_MIN, Math.floor(available / Math.max(columns.length, 1))),
  );
  const width = columns.length * col;
  const plotH = PLOT_H - PAD_TOP - PAD_BOTTOM;
  const y = (v: number) => PAD_TOP + (1 - v) * plotH;
  const cx = (i: number) => i * col + col / 2;
  const points = columns
    .map((c, i) => (c.passRate === null ? null : { x: cx(i), y: y(c.passRate) }))
    .filter((p): p is { x: number; y: number } => p !== null);
  const path = points.map((p, i) => `${i === 0 ? "M" : "L"}${p.x},${p.y}`).join(" ");
  const ticks = [0, 0.25, 0.5, 0.75, 1];
  const watchTop = threshold === null ? null : Math.min(1, threshold + 0.05);

  return (
    <div className="vchart">
      <div className="vchart-axis" style={{ width: AXIS }} aria-hidden="true">
        <div style={{ height: 40 }} />
        <svg width={AXIS} height={PLOT_H} aria-hidden="true">
          {ticks.map((t) => (
            <text key={t} x={AXIS - 8} y={y(t) + 4} textAnchor="end" className="vchart-tick">
              {Math.round(t * 100)}%
            </text>
          ))}
        </svg>
        <div className="vchart-rowlabels">
          <span>Change</span>
          <span>Cost / run</span>
          <span>p95</span>
          <span>Published</span>
        </div>
      </div>
      <div className="vchart-scroll" ref={scroller}>
        <div className="vchart-body" style={{ width }}>
          <div
            className="vchart-head"
            style={{ gridTemplateColumns: `repeat(${columns.length}, ${col}px)` }}
          >
            {columns.map((c) => (
              <button
                key={c.id}
                type="button"
                className="vchart-col-head"
                aria-pressed={selectedId === c.id}
                onClick={() => onSelect?.(c.id)}
                title={c.label || `Version ${c.version}`}
              >
                <span className="vchart-version">v{c.version}</span>
                <span className="vchart-label">{c.label || " "}</span>
              </button>
            ))}
          </div>
          <svg
            width={width}
            height={PLOT_H}
            role="img"
            aria-label={describe(columns, threshold)}
            className="vchart-plot"
          >
            {threshold !== null ? (
              <>
                <rect
                  x="0"
                  y={y(threshold)}
                  width={width}
                  height={y(0) - y(threshold)}
                  fill="var(--zone-critical)"
                  opacity="0.32"
                />
                {watchTop !== null ? (
                  <rect
                    x="0"
                    y={y(watchTop)}
                    width={width}
                    height={y(threshold) - y(watchTop)}
                    fill="var(--zone-watch)"
                    opacity="0.65"
                  />
                ) : null}
                <line
                  x1="0"
                  x2={width}
                  y1={y(threshold)}
                  y2={y(threshold)}
                  stroke="var(--red)"
                  strokeDasharray="4 3"
                  strokeWidth="1"
                />
              </>
            ) : null}
            {ticks.map((t) => (
              <line
                key={t}
                x1="0"
                x2={width}
                y1={y(t)}
                y2={y(t)}
                stroke="var(--grid)"
                strokeWidth="1"
                opacity={t === 0 || t === 1 ? 1 : 0.6}
              />
            ))}
            {columns.map((c, i) => (
              <line
                key={c.id}
                x1={i * col}
                x2={i * col}
                y1={PAD_TOP}
                y2={PLOT_H - PAD_BOTTOM}
                stroke="var(--grid-faint)"
                strokeWidth="1"
              />
            ))}
            {columns.map((c, i) =>
              selectedId === c.id ? (
                <rect
                  key={`sel-${c.id}`}
                  x={i * col + 1}
                  y="0"
                  width={col - 2}
                  height={PLOT_H}
                  fill="var(--blue)"
                  opacity="0.07"
                />
              ) : null,
            )}
            {path ? (
              <path
                d={path}
                fill="none"
                stroke="var(--blue)"
                strokeWidth="1.5"
                strokeLinejoin="round"
              />
            ) : null}
            {columns.map((c, i) => {
              if (c.passRate === null) {
                return c.isRunning ? (
                  <circle
                    key={c.id}
                    cx={cx(i)}
                    cy={y(0.5)}
                    r="4"
                    fill="none"
                    stroke="var(--ink-3)"
                    strokeDasharray="2 2"
                  />
                ) : null;
              }
              const ink = c.regressed > 0 ? "var(--red)" : "var(--blue)";
              return (
                <g key={c.id}>
                  {c.ciLow !== null && c.ciHigh !== null ? (
                    <>
                      <line
                        x1={cx(i)}
                        x2={cx(i)}
                        y1={y(c.ciHigh)}
                        y2={y(c.ciLow)}
                        stroke={ink}
                        strokeWidth="1.5"
                      />
                      <line
                        x1={cx(i) - 5}
                        x2={cx(i) + 5}
                        y1={y(c.ciHigh)}
                        y2={y(c.ciHigh)}
                        stroke={ink}
                        strokeWidth="1.5"
                      />
                      <line
                        x1={cx(i) - 5}
                        x2={cx(i) + 5}
                        y1={y(c.ciLow)}
                        y2={y(c.ciLow)}
                        stroke={ink}
                        strokeWidth="1.5"
                      />
                    </>
                  ) : null}
                  {c.regressed > 0 ? (
                    <path
                      d={`M${cx(i)},${y(c.passRate) - 6} L${cx(i) + 5.5},${y(c.passRate) + 4} L${cx(i) - 5.5},${y(c.passRate) + 4} Z`}
                      fill={ink}
                      stroke="var(--paper-raised)"
                      strokeWidth="1.2"
                    />
                  ) : (
                    <circle
                      cx={cx(i)}
                      cy={y(c.passRate)}
                      r="4.5"
                      fill={ink}
                      stroke="var(--paper-raised)"
                      strokeWidth="1.5"
                    />
                  )}
                </g>
              );
            })}
          </svg>
          <div
            className="vchart-rows"
            style={{ gridTemplateColumns: `repeat(${columns.length}, ${col}px)` }}
          >
            {columns.map((c, i) => {
              const prev = i > 0 ? columns[i - 1] : undefined;
              const delta =
                c.passRate !== null && prev?.passRate != null ? c.passRate - prev.passRate : null;
              return (
                <div key={c.id} className="vchart-cell-stack" data-selected={selectedId === c.id}>
                  <span className="vchart-cell">
                    {delta === null ? (
                      <span className="faint">{c.isRunning ? "running" : "—"}</span>
                    ) : (
                      <span
                        className="delta"
                        data-dir={c.regressed > 0 ? "down" : delta > 0.0005 ? "up" : "flat"}
                      >
                        {pp(delta)}
                      </span>
                    )}
                  </span>
                  <span className="vchart-cell">{cost(c.costMicroUsd, c.isCostPartial)}</span>
                  <span className="vchart-cell">{ms(c.latencyP95Ms)}</span>
                  <span className="vchart-cell faint" title={c.publishedAt}>
                    {ago(c.publishedAt)}
                  </span>
                </div>
              );
            })}
          </div>
        </div>
      </div>
    </div>
  );
}

function describe(columns: ChartColumn[], threshold: number | null): string {
  const measured = columns.filter((c) => c.passRate !== null);
  const last = measured.at(-1);
  const parts = [`Pass rate across ${columns.length} versions.`];
  if (last) parts.push(`Latest measured version ${last.version}: ${pct(last.passRate)}.`);
  if (threshold !== null) parts.push(`Gate minimum ${pct(threshold)}.`);
  const regressed = columns.filter((c) => c.regressed > 0).map((c) => `v${c.version}`);
  if (regressed.length > 0) parts.push(`Regressions in ${regressed.join(", ")}.`);
  return parts.join(" ");
}

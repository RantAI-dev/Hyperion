import type { VersionQuality } from "./types";

/** One version as the chart draws it: oldest first, measured by one suite's run. */
export interface Column {
  versionId: string;
  version: number;
  label: string;
  publishedAt: string;
  runId: string | null;
  passRate: number | null;
  ciLow: number | null;
  ciHigh: number | null;
  costMicroUsd: number | null;
  latencyP95Ms: number | null;
  regressed: number;
  improved: number;
  gateIsPassed: boolean | null;
  isRunning: boolean;
  /** Pass-rate change from the previous measured version, or null for the first. */
  delta: number | null;
}

/** Suite keys in the order they first appear, newest version first, as the API returns them. */
export function suiteKeys(quality: VersionQuality[]): string[] {
  const keys: string[] = [];
  for (const v of quality) {
    for (const r of v.runs) if (!keys.includes(r.suiteKey)) keys.push(r.suiteKey);
  }
  return keys;
}

/** The chart's columns for one suite, oldest version first. */
export function columnsFor(quality: VersionQuality[], suiteKey: string | null): Column[] {
  let previous: number | null = null;
  return [...quality].reverse().map((v) => {
    const run = v.runs.find((r) => r.suiteKey === suiteKey) ?? null;
    const passRate = run?.passRate ?? null;
    const delta = passRate !== null && previous !== null ? passRate - previous : null;
    if (passRate !== null) previous = passRate;
    return {
      versionId: v.version.id,
      version: v.version.version,
      label: v.version.label,
      publishedAt: v.version.publishedAt,
      runId: run?.runId ?? null,
      passRate,
      ciLow: run?.ciLow ?? null,
      ciHigh: run?.ciHigh ?? null,
      costMicroUsd: run ? run.costMicroUsd : null,
      latencyP95Ms: run?.latencyP95Ms ?? null,
      regressed: run?.regressed ?? 0,
      improved: run?.improved ?? 0,
      gateIsPassed: run?.gateIsPassed ?? null,
      isRunning: run !== null && (run.status === "queued" || run.status === "running"),
      delta,
    };
  });
}

export interface Plot {
  width: number;
  height: number;
  /** Polyline through measured versions, empty when fewer than two are measured. */
  path: string;
  points: {
    x: number;
    y: number;
    low: number | null;
    high: number | null;
    isWorse: boolean;
    column: Column;
  }[];
  ticks: { y: number; value: number }[];
  columnX: (index: number) => number;
}

/** Chart geometry for `columns` in a `width` × `height` box with `pad` pixels above and below. */
export function plot(columns: Column[], width: number, height: number, pad = 10): Plot {
  const step = columns.length > 0 ? width / columns.length : width;
  const columnX = (i: number) => step * i + step / 2;
  const y = (v: number) => pad + (1 - Math.min(1, Math.max(0, v))) * (height - pad * 2);
  const points = columns.flatMap((column, i) =>
    column.passRate === null
      ? []
      : [
          {
            x: columnX(i),
            y: y(column.passRate),
            low: column.ciLow === null ? null : y(column.ciLow),
            high: column.ciHigh === null ? null : y(column.ciHigh),
            isWorse: column.regressed > 0,
            column,
          },
        ],
  );
  const path =
    points.length > 1
      ? points.map((p, i) => `${i === 0 ? "M" : "L"}${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ")
      : "";
  const ticks = [0, 0.5, 1].map((value) => ({ value, y: y(value) }));
  return { width, height, path, points, ticks, columnX };
}

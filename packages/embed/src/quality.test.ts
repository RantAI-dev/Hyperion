import { describe, expect, test } from "bun:test";
import { columnsFor, plot, suiteKeys } from "./quality";
import type { VersionQuality, VersionRunQuality } from "./types";

const run = (
  suiteKey: string,
  passRate: number | null,
  extra: Partial<VersionRunQuality> = {},
) => ({
  runId: `r-${suiteKey}-${passRate}`,
  suiteKey,
  status: "succeeded",
  passRate,
  ciLow: passRate === null ? null : passRate - 0.05,
  ciHigh: passRate === null ? null : passRate + 0.05,
  costMicroUsd: 1000,
  latencyP95Ms: 2000,
  regressed: 0,
  improved: 0,
  gateIsPassed: true,
  ...extra,
});
const version = (n: number, runs: VersionRunQuality[]): VersionQuality => ({
  version: {
    id: `v${n}`,
    version: n,
    label: "",
    changeKinds: [],
    publishedAt: "2026-12-01T00:00:00Z",
  },
  runs,
});

// Newest first, as the API returns it.
const quality = [
  version(3, [run("main", 0.9), run("safety", 1)]),
  version(2, [run("main", null, { status: "running" })]),
  version(1, [run("main", 0.8, { regressed: 0 })]),
];

describe("quality columns", () => {
  test("suite keys keep first-seen order", () => {
    expect(suiteKeys(quality)).toEqual(["main", "safety"]);
    expect(suiteKeys([])).toEqual([]);
  });

  test("columns run oldest first and skip unmeasured versions when computing deltas", () => {
    const cols = columnsFor(quality, "main");
    expect(cols.map((c) => c.version)).toEqual([1, 2, 3]);
    expect(cols[0]?.delta).toBeNull();
    expect(cols[1]?.isRunning).toBe(true);
    expect(cols[1]?.delta).toBeNull();
    expect(cols[2]?.delta).toBeCloseTo(0.1);
  });

  test("a version without a run for the suite has no numbers", () => {
    const cols = columnsFor(quality, "safety");
    expect(cols[0]?.passRate).toBeNull();
    expect(cols[0]?.costMicroUsd).toBeNull();
    expect(cols[0]?.runId).toBeNull();
    expect(cols[2]?.passRate).toBe(1);
  });
});

describe("plot", () => {
  test("places points in the middle of their columns and inverts the y axis", () => {
    const p = plot(columnsFor(quality, "main"), 300, 120, 10);
    expect(p.points.map((pt) => pt.x)).toEqual([50, 250]);
    expect(p.points[0]?.y).toBeCloseTo(10 + 0.2 * 100);
    expect(p.path.startsWith("M50.0,")).toBe(true);
    expect(p.ticks.map((t) => t.y)).toEqual([110, 60, 10]);
  });

  test("clamps out-of-range rates and draws no line for one point", () => {
    const single = plot(columnsFor([version(1, [run("main", 1.4)])], "main"), 60, 120, 10);
    expect(single.points[0]?.y).toBe(10);
    expect(single.path).toBe("");
    expect(plot([], 60, 120).points).toEqual([]);
  });
});

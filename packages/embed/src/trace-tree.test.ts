import { describe, expect, test } from "bun:test";
import { spanRows } from "./trace-tree";
import type { Span } from "./types";

const span = (
  spanId: string,
  parentSpanId: string | null,
  startMs: number,
  durationMs: number,
): Span => ({
  spanId,
  parentSpanId,
  name: spanId,
  operation: null,
  status: "ok",
  input: null,
  output: null,
  startedAt: new Date(Date.parse("2026-12-10T00:00:00Z") + startMs).toISOString(),
  durationMs,
});

describe("spanRows", () => {
  test("orders parents before children and children by start time", () => {
    const rows = spanRows([
      span("b", "root", 500, 100),
      span("root", null, 0, 1000),
      span("a", "root", 100, 100),
      span("a1", "a", 120, 50),
    ]);
    expect(rows.map((r) => [r.span.spanId, r.depth])).toEqual([
      ["root", 0],
      ["a", 1],
      ["a1", 2],
      ["b", 1],
    ]);
    expect(rows[0]?.width).toBe(1);
    expect(rows[3]?.offset).toBeCloseTo(0.5);
  });

  test("a span whose parent is missing becomes a root", () => {
    const rows = spanRows([span("orphan", "gone", 0, 10)]);
    expect(rows).toHaveLength(1);
    expect(rows[0]?.depth).toBe(0);
  });

  test("a parent cycle still lists every span once", () => {
    const rows = spanRows([span("x", "y", 0, 10), span("y", "x", 5, 10)]);
    expect(rows.map((r) => r.span.spanId).sort()).toEqual(["x", "y"]);
  });

  test("empty input and zero-length spans", () => {
    expect(spanRows([])).toEqual([]);
    const rows = spanRows([span("only", null, 0, 0)]);
    expect(rows[0]?.width).toBeGreaterThan(0);
  });
});

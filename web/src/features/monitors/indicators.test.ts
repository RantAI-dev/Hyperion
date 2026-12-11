import { describe, expect, test } from "bun:test";
import { indicatorOf, indicatorValue } from "./indicators";

describe("indicatorValue", () => {
  const cost = indicatorOf("cost_per_trace_micro_usd");

  test("a complete value reads in the indicator's units", () => {
    expect(indicatorValue(cost, 5000, false)).toBe(cost.format(5000));
  });

  test("a value that left out unpriced traces reads as a floor", () => {
    expect(indicatorValue(cost, 5000, true)).toBe(`at least ${cost.format(5000)}`);
  });

  test("no value reads the way the indicator says so", () => {
    expect(indicatorValue(cost, null, true)).toBe(cost.format(null));
  });
});

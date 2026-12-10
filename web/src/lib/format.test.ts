import { describe, expect, test } from "bun:test";
import { ago, cost, direction, ms, pct, pp, slug, span, usd } from "./format";

describe("format", () => {
  test("percentages and point deltas", () => {
    expect(pct(0.9)).toBe("90%");
    expect(pct(null)).toBe("—");
    expect(pp(0.042)).toBe("+4.2 pp");
    expect(pp(-0.1)).toBe("−10.0 pp");
    expect(pp(0.0001)).toBe("±0 pp");
  });

  test("direction ignores noise", () => {
    expect(direction(0.0001)).toBe("flat");
    expect(direction(-0.2)).toBe("down");
    expect(direction(0.2)).toBe("up");
    expect(direction(null)).toBe("flat");
  });

  test("money keeps fractions of a cent", () => {
    expect(usd(0)).toBe("$0");
    expect(usd(1234)).toBe("$0.0012");
    expect(usd(1_250_000)).toBe("$1.25");
    expect(usd(250_000_000)).toBe("$250");
  });

  test("durations", () => {
    expect(ms(840)).toBe("840 ms");
    expect(ms(2345)).toBe("2.35 s");
    expect(ms(125_000)).toBe("2 m 5 s");
  });

  test("relative time", () => {
    const now = Date.parse("2026-12-10T12:00:00.000Z");
    expect(ago("2026-12-10T11:59:50.000Z", now)).toBe("just now");
    expect(ago("2026-12-10T11:00:00.000Z", now)).toBe("1 hour ago");
  });

  test("window spans use the largest whole unit", () => {
    expect(span(1)).toBe("1 minute");
    expect(span(15)).toBe("15 minutes");
    expect(span(60)).toBe("1 hour");
    expect(span(90)).toBe("90 minutes");
    expect(span(1440)).toBe("1 day");
    expect(span(10080)).toBe("7 days");
    expect(span(0)).toBe("0 minutes");
  });

  test("keys are lower kebab-case ASCII with accents folded", () => {
    expect(slug("Support Bot (prod)")).toBe("support-bot-prod");
    expect(slug("  Café — Pesanan  ")).toBe("cafe-pesanan");
    expect(slug("!!!")).toBe("");
    expect(slug("a".repeat(80))).toHaveLength(64);
  });
});

describe("cost", () => {
  test("an unknown price is never zero", () => {
    expect(cost(null)).toBe("—");
    expect(cost(null, true)).toBe("—");
  });

  test("a partial sum says it is a lower bound", () => {
    expect(cost(1_250_000, true)).toBe("at least $1.25");
    expect(cost(1_250_000)).toBe("$1.25");
    expect(cost(0)).toBe("$0");
  });
});

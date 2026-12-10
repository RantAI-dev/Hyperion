import { describe, expect, test } from "bun:test";
import { ago, duration, pct, pp, usd } from "./format";

describe("format", () => {
  test("percentages follow the locale", () => {
    expect(pct(0.913, "en")).toBe("91.3%");
    expect(pct(0.913, "id")).toBe("91,3%");
    expect(pct(null, "en")).toBe("—");
    expect(pct(Number.NaN, "en")).toBe("—");
  });

  test("point deltas are signed with a true minus and round tiny changes to zero", () => {
    expect(pp(0.03, "en")).toBe("+3.0 pp");
    expect(pp(-0.11, "en")).toBe("−11.0 pp");
    expect(pp(0.0001, "en")).toBe("0.0 pp");
    expect(pp(-0.11, "id")).toBe("−11,0 pp");
    expect(pp(null, "en")).toBe("—");
  });

  test("cost keeps sub-cent amounts readable", () => {
    expect(usd(410_000, "en")).toBe("$0.41");
    expect(usd(260, "en")).toBe("$0.0003");
    expect(usd(0, "en")).toBe("$0.00");
    expect(usd(null, "en")).toBe("—");
  });

  test("durations switch from ms to s at one second", () => {
    expect(duration(850, "en")).toBe("850 ms");
    expect(duration(2100, "en")).toBe("2.1 s");
    expect(duration(12_400, "en")).toBe("12.4 s");
    expect(duration(undefined, "en")).toBe("—");
  });

  test("relative times use the largest unit and the locale", () => {
    const now = Date.parse("2026-12-10T08:00:00Z");
    expect(ago("2026-12-10T05:00:00Z", "en", now)).toBe("3 hours ago");
    expect(ago("2026-12-07T08:00:00Z", "id", now)).toBe("3 hari yang lalu");
    expect(ago("2026-12-10T07:59:40Z", "en", now)).toBe("this minute");
    expect(ago("not a date", "en", now)).toBe("—");
    expect(ago(null, "en", now)).toBe("—");
  });
});

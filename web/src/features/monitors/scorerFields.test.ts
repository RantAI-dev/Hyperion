import { describe, expect, test } from "bun:test";
import { filterPhrases, idleMinutesOf, percentOf, rateOf, splitTags } from "./scorerFields";

describe("filterPhrases", () => {
  test("an empty filter has no conditions", () => {
    expect(filterPhrases({})).toEqual([]);
    expect(filterPhrases({ tags: [] })).toEqual([]);
  });
  test("each condition reads in order", () => {
    expect(
      filterPhrases({ targetKey: "support-bot", environment: "production", tags: ["a", "b"] }),
    ).toEqual(["agent support-bot", "in production", "tagged a, b"]);
  });
});

describe("rateOf", () => {
  test("a percentage becomes a share", () => {
    expect(rateOf("10")).toBe(0.1);
    expect(rateOf("0")).toBe(0);
    expect(rateOf("100")).toBe(1);
    expect(rateOf("2.5")).toBe(0.025);
  });
  test("empty, out of range or non-numeric is no rate", () => {
    expect(rateOf("")).toBeNull();
    expect(rateOf("101")).toBeNull();
    expect(rateOf("-1")).toBeNull();
    expect(rateOf("ten")).toBeNull();
  });
});

test("percentOf drops float noise", () => {
  expect(percentOf(0.07)).toBe("7");
  expect(percentOf(0.025)).toBe("2.5");
});

test("splitTags trims and drops empties", () => {
  expect(splitTags(" checkout, , id-ID ,")).toEqual(["checkout", "id-ID"]);
});

describe("idleMinutesOf", () => {
  test("reads whole minutes from 5 to a day", () => {
    expect(idleMinutesOf("5")).toBe(5);
    expect(idleMinutesOf(" 30 ")).toBe(30);
    expect(idleMinutesOf("1440")).toBe(1440);
  });

  test("refuses a value the API would refuse", () => {
    for (const text of ["", "4", "1441", "2.5", "-10", "thirty", "1e3"]) {
      expect(idleMinutesOf(text)).toBeNull();
    }
  });
});

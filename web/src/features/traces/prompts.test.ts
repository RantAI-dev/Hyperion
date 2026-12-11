import { describe, expect, test } from "bun:test";
import type { Span } from "../../lib/types";
import { promptFilter, promptsOf } from "./prompts";

describe("promptFilter", () => {
  test("reads a key and a version from the link", () => {
    expect(promptFilter({ promptKey: "support-reply", promptVersion: 3 })).toEqual({
      promptKey: "support-reply",
      promptVersion: 3,
    });
    expect(promptFilter({ promptKey: "support-reply", promptVersion: "12" })).toEqual({
      promptKey: "support-reply",
      promptVersion: 12,
    });
  });

  test("drops a version that is not a positive whole number", () => {
    for (const promptVersion of [0, -1, 2.5, "02", "latest", null]) {
      expect(promptFilter({ promptKey: "a", promptVersion }).promptVersion).toBeUndefined();
    }
  });

  test("drops a version without a key, which the API refuses", () => {
    expect(promptFilter({ promptVersion: 3 })).toEqual({
      promptKey: undefined,
      promptVersion: undefined,
    });
    expect(promptFilter({ promptKey: "", promptVersion: 3 }).promptKey).toBeUndefined();
  });
});

const span = (promptKey: string | null, promptVersion: number | null): Span =>
  ({ promptKey, promptVersion }) as Span;

describe("promptsOf", () => {
  test("lists each prompt version once, in span order", () => {
    expect(
      promptsOf([span("a", 1), span(null, null), span("b", 2), span("a", 1), span("a", 2)]),
    ).toEqual([
      { key: "a", version: 1 },
      { key: "b", version: 2 },
      { key: "a", version: 2 },
    ]);
  });

  test("keeps a key whose version was not sent", () => {
    expect(promptsOf([span("a", null)])).toEqual([{ key: "a", version: null }]);
  });
});

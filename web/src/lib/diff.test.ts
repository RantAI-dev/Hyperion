import { describe, expect, test } from "bun:test";
import { diffLines } from "./diff";

const kinds = (before: string, after: string) =>
  diffLines(before, after).map((l) => `${l.kind[0]}:${l.text}`);

describe("diffLines", () => {
  test("identical text is all unchanged", () => {
    expect(kinds("a\nb", "a\nb")).toEqual(["s:a", "s:b"]);
  });

  test("a changed line is a removal followed by an addition", () => {
    expect(
      kinds("You are polite.\nAnswer in English.", "You are polite.\nAnswer in Indonesian."),
    ).toEqual(["s:You are polite.", "r:Answer in English.", "a:Answer in Indonesian."]);
  });

  test("insertions and deletions at the edges", () => {
    expect(kinds("b\nc", "a\nb")).toEqual(["a:a", "s:b", "r:c"]);
  });

  test("empty before", () => {
    expect(kinds("", "x")).toEqual(["r:", "a:x"]);
  });
});

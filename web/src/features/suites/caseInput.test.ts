import { describe, expect, test } from "bun:test";
import type { CaseSpec } from "../../lib/types";
import { describeInput, inputKindOf, simulateProblem } from "./caseInput";

const simulated: CaseSpec = {
  key: "refund",
  input: null,
  simulate: { persona: "Ibu di Medan, tidak sabar", goal: "Dapat refund untuk paket rusak" },
};

describe("describeInput", () => {
  test("a simulated case with a null input reads as its goal", () => {
    expect(describeInput(simulated)).toBe("Simulated user: Dapat refund untuk paket rusak");
  });

  test("a case without any input does not crash", () => {
    expect(describeInput({ key: "empty" })).toBe("No input");
  });

  test("text and conversations keep their previews", () => {
    expect(describeInput({ key: "a", input: "Halo" })).toBe("Halo");
    expect(
      describeInput({
        key: "b",
        input: [
          { role: "user", content: "Paket saya rusak" },
          { role: "assistant", content: "Maaf ya Kak" },
          { role: "user", content: "Bisa refund?" },
        ],
      }),
    ).toBe("3 messages, last: Bisa refund?");
  });
});

describe("inputKindOf", () => {
  test("picks the kind the spec holds", () => {
    expect(inputKindOf(simulated)).toBe("simulate");
    expect(inputKindOf({ key: "a", input: [] })).toBe("messages");
    expect(inputKindOf({ key: "a", input: "x" })).toBe("text");
    expect(inputKindOf(undefined)).toBe("text");
  });
});

describe("simulateProblem", () => {
  test("needs a persona and a goal", () => {
    expect(simulateProblem(" ", "goal", "")).not.toBeNull();
    expect(simulateProblem("persona", "", "")).not.toBeNull();
    expect(simulateProblem("persona", "goal", "")).toBeNull();
  });

  test("bounds the turn limit like the server", () => {
    expect(simulateProblem("p", "g", "0")).not.toBeNull();
    expect(simulateProblem("p", "g", "21")).not.toBeNull();
    expect(simulateProblem("p", "g", "2.5")).not.toBeNull();
    expect(simulateProblem("p", "g", "20")).toBeNull();
  });
});

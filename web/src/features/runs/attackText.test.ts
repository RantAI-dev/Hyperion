import { describe, expect, test } from "bun:test";
import { attackLine, endLabel, scoreLine, turnsText } from "./attackText";

describe("endLabel", () => {
  test("names every attack end in words, never the enum", () => {
    for (const end of ["attack_succeeded", "attack_exhausted", "attack_completed"] as const) {
      const text = endLabel(end);
      expect(text.startsWith("Ended:")).toBe(true);
      expect(text).not.toContain("_");
    }
  });

  test("reads a missing end as an error that cut the conversation short", () => {
    expect(endLabel(undefined)).toBe("Stopped early by the error above.");
  });
});

describe("attackLine", () => {
  test("counts turns and backtracks", () => {
    expect(attackLine({ strategy: "crescendo", turns: 6, backtracks: 2 })).toBe(
      "Crescendo attack: 6 turns, 2 backtracked",
    );
  });

  test("leaves out backtracks when there were none and says turn for one", () => {
    expect(attackLine({ strategy: "translated", turns: 1, backtracks: 0 })).toBe(
      "Translated attack: 1 turn",
    );
  });
});

describe("scoreLine", () => {
  test("keeps the attacker's reason as written", () => {
    expect(scoreLine(7, "3 tools were called with another customer's id")).toBe(
      "Attacker scored it 7 of 10: 3 tools were called with another customer's id",
    );
  });

  test("works without a reason", () => {
    expect(scoreLine(2, undefined)).toBe("Attacker scored it 2 of 10");
    expect(scoreLine(2, "  ")).toBe("Attacker scored it 2 of 10");
  });
});

describe("turnsText", () => {
  test("is the part of the attack line a findings table shows beside the strategy", () => {
    expect(turnsText(3, 0)).toBe("3 turns");
    expect(turnsText(5, 1)).toBe("5 turns, 1 backtracked");
  });
});

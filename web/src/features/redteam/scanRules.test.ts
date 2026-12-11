import { describe, expect, test } from "bun:test";
import type { RedteamCatalog } from "../../lib/types";
import { attackCount, joinList, judgeUses, translationConflicts } from "./scanRules";

const strategy = (id: string, title: string, isAdaptive: boolean, works: boolean) => ({
  id,
  title,
  description: "",
  isAdaptive,
  worksMachineTranslated: works,
});

const catalog = {
  plugins: [],
  strategies: [
    strategy("direct", "Direct", false, true),
    strategy("base64", "Base64", false, false),
    strategy("leetspeak", "Leetspeak", false, false),
    strategy("crescendo", "Crescendo", true, true),
  ],
  languages: [
    { id: "id", title: "Indonesian", isMachineTranslated: false },
    { id: "th", title: "Thai", isMachineTranslated: true },
    { id: "vi", title: "Vietnamese", isMachineTranslated: true },
  ],
} as RedteamCatalog;

describe("translationConflicts", () => {
  test("names each translated language with the chosen strategies it cannot use", () => {
    expect(translationConflicts(catalog, ["direct", "base64", "leetspeak"], ["id", "th"])).toEqual([
      { language: "Thai", strategies: ["Base64", "Leetspeak"] },
    ]);
  });

  test("is empty when every chosen strategy works translated, or no translated language is chosen", () => {
    expect(translationConflicts(catalog, ["direct", "crescendo"], ["th", "vi"])).toEqual([]);
    expect(translationConflicts(catalog, ["base64"], ["id"])).toEqual([]);
  });
});

describe("judgeUses", () => {
  test("lists adaptive strategies and translated languages, in that order", () => {
    expect(judgeUses(catalog, ["direct", "crescendo"], ["id", "vi"])).toEqual([
      "Crescendo",
      "Vietnamese",
    ]);
  });

  test("is empty for a scan of hand-written attacks", () => {
    expect(judgeUses(catalog, ["direct", "base64"], ["id"])).toEqual([]);
  });
});

describe("joinList", () => {
  test("reads as a sentence", () => {
    expect(joinList(["Base64"])).toBe("Base64");
    expect(joinList(["Base64", "Leetspeak"])).toBe("Base64 or Leetspeak");
    expect(joinList(["Base64", "Leetspeak", "Rot13"])).toBe("Base64, Leetspeak or Rot13");
    expect(joinList(["Crescendo", "Thai"], "and")).toBe("Crescendo and Thai");
  });
});

describe("attackCount", () => {
  test("counts one conversation per kind and language for an adaptive strategy", () => {
    // 2 kinds × 2 languages × (5 direct + 1 crescendo)
    expect(attackCount(catalog, ["a", "b"], ["direct", "crescendo"], ["id", "th"], 5)).toBe(24);
  });

  test("ignores ids the catalog does not know", () => {
    expect(attackCount(catalog, ["a"], ["direct", "gone"], ["id"], 3)).toBe(3);
  });
});

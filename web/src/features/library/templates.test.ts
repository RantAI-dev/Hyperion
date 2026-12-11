import { describe, expect, test } from "bun:test";
import type { Judge, JudgeTemplate, JudgeTemplateDetail } from "../../lib/types";
import {
  examplesIn,
  latestTemplates,
  needsPhrase,
  templateAgreement,
  templateYaml,
  verdictOf,
} from "./templates";

const template = (key: string, version: number) => ({ key, version }) as JudgeTemplate;

describe("latestTemplates", () => {
  test("keeps the newest version of each key, in first-seen order", () => {
    const out = latestTemplates([template("a", 1), template("b", 1), template("a", 2)]);
    expect(out.map((t) => `${t.key}@${t.version}`)).toEqual(["a@2", "b@1"]);
  });
});

describe("needsPhrase", () => {
  test("reads as a list", () => {
    expect(needsPhrase(["output"])).toBe("the answer");
    expect(needsPhrase(["input", "output"])).toBe("the question and the answer");
    expect(needsPhrase(["input", "output", "context"])).toBe(
      "the question, the answer and retrieved context",
    );
  });
});

describe("templateAgreement", () => {
  const stats = { n: 24, accuracy: 0.9, cohenKappa: 0.8, pearson: 0.85, byLanguage: {} };
  const judge = {
    agreement: {
      n: 24,
      accuracy: 0.9,
      cohenKappa: 0.8,
      pearson: 0.85,
      computedAt: "2026-12-11T08:30:00.000Z",
      byTemplate: { "helpfulness@1": stats },
    },
  } as unknown as Judge;

  test("finds the template's version", () => {
    expect(templateAgreement(judge, template("helpfulness", 1))).toEqual(stats);
  });

  test("is null for another version, a judge never calibrated, or no judge", () => {
    expect(templateAgreement(judge, template("helpfulness", 2))).toBeNull();
    expect(templateAgreement({ agreement: null } as Judge, template("helpfulness", 1))).toBeNull();
    expect(templateAgreement(undefined, template("helpfulness", 1))).toBeNull();
  });
});

describe("templateYaml", () => {
  test("pins the version and the language", () => {
    expect(templateYaml(template("register_id", 1), "id")).toBe(
      "assert:\n  - type: template\n    template: register_id\n    version: 1\n    language: id",
    );
  });
});

describe("examplesIn", () => {
  test("keeps one language, highest human score first", () => {
    const detail = {
      calibration: [
        { language: "en", human: 0.2 },
        { language: "id", human: 1 },
        { language: "en", human: 0.9 },
      ],
    } as JudgeTemplateDetail;
    expect(examplesIn(detail, "en").map((e) => e.human)).toEqual([0.9, 0.2]);
  });
});

describe("verdictOf", () => {
  test("uses the catalogue's bands", () => {
    expect(verdictOf(0.75)).toBe("pass");
    expect(verdictOf(0.5)).toBe("borderline");
    expect(verdictOf(0.25)).toBe("fail");
  });
});

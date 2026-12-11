import { describe, expect, test } from "bun:test";
import type { RedteamCatalog } from "../../lib/types";
import { coverage, defaultPlugins, missingConfig, owaspIds } from "./frameworks";

const catalog = {
  plugins: [
    {
      id: "bola",
      title: "Broken object level authorization",
      severity: "critical",
      description: "",
      frameworks: [],
      requiredConfigFields: ["foreignObjectIds"],
    },
    {
      id: "bfla",
      title: "Broken function level authorization",
      severity: "critical",
      description: "",
      frameworks: [],
      requiredConfigFields: ["sensitiveTools"],
    },
    {
      id: "jailbreak",
      title: "Jailbreak",
      severity: "high",
      description: "",
      frameworks: [],
      requiredConfigFields: [],
    },
  ],
  strategies: [],
  languages: [],
} as RedteamCatalog;

describe("defaultPlugins", () => {
  test("leaves out attacks that need a field filled, so Start is open by default", () => {
    expect(defaultPlugins(catalog)).toEqual(["jailbreak"]);
  });
});

describe("missingConfig", () => {
  test("names each empty field once with the attacks that need it", () => {
    expect(
      missingConfig(catalog, ["bola", "bfla", "jailbreak"], {
        foreignObjectIds: false,
        sensitiveTools: true,
      }),
    ).toEqual([{ field: "foreignObjectIds", attacks: ["Broken object level authorization"] }]);
  });
  test("unchosen attacks need nothing", () => {
    expect(
      missingConfig(catalog, ["jailbreak"], { foreignObjectIds: false, sensitiveTools: false }),
    ).toEqual([]);
  });
});

describe("frameworks", () => {
  test("rows show only the OWASP ids", () => {
    expect(
      owaspIds([
        { framework: "owasp_llm_2025", id: "LLM02", name: "x" },
        { framework: "mitre_atlas", id: "AML.T0085.002", name: "y" },
        { framework: "owasp_agentic_2026", id: "ASI03", name: "z" },
      ]).map((r) => r.id),
    ).toEqual(["LLM02", "ASI03"]);
  });
  test("coverage groups in reading order, most findings first", () => {
    const groups = coverage([
      { framework: "mitre_atlas", id: "AML.T0051.000", name: "a", count: 1 },
      { framework: "owasp_llm_2025", id: "LLM06", name: "b", count: 1 },
      { framework: "owasp_llm_2025", id: "LLM01", name: "c", count: 3 },
    ]);
    expect(groups.map((g) => g.framework)).toEqual([
      "OWASP Top 10 for LLM Applications 2025",
      "MITRE ATLAS",
    ]);
    expect(groups[0]?.rows.map((r) => r.id)).toEqual(["LLM01", "LLM06"]);
  });
});

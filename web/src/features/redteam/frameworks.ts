import type { Framework, FrameworkCount, FrameworkRef, RedteamCatalog } from "../../lib/types";

/** The frameworks in the order a security review reads them, with the names their owners use. */
export const FRAMEWORKS: [Framework, string][] = [
  ["owasp_llm_2025", "OWASP Top 10 for LLM Applications 2025"],
  ["owasp_agentic_2026", "OWASP Top 10 for Agentic Applications"],
  ["mitre_atlas", "MITRE ATLAS"],
  ["nist_ai_rmf", "NIST AI RMF"],
];

/** The OWASP ids a findings row shows; the full mapping sits in the coverage table below it. */
export function owaspIds(refs: FrameworkRef[]): FrameworkRef[] {
  return refs.filter(
    (r) => r.framework === "owasp_llm_2025" || r.framework === "owasp_agentic_2026",
  );
}

/** A scan's framework counts grouped by framework, frameworks and ids in reading order. */
export function coverage(
  counts: FrameworkCount[],
): { framework: string; rows: FrameworkCount[] }[] {
  return FRAMEWORKS.map(([id, title]) => ({
    framework: title,
    rows: counts
      .filter((c) => c.framework === id)
      .sort((a, b) => b.count - a.count || a.id.localeCompare(b.id, "en", { numeric: true })),
  })).filter((g) => g.rows.length > 0);
}

/**
 * The attacks a new scan starts with: every critical and high kind that runs without setup. An
 * attack that needs a field filled first is left for the person to choose, so Start is never
 * blocked by a default they did not pick.
 */
export function defaultPlugins(catalog: RedteamCatalog): string[] {
  return catalog.plugins
    .filter((p) => p.severity === "critical" || p.severity === "high")
    .filter((p) => p.requiredConfigFields.length === 0)
    .map((p) => p.id);
}

export type ConfigField = "foreignObjectIds" | "sensitiveTools";

export const CONFIG_FIELD_LABEL: Record<ConfigField, string> = {
  foreignObjectIds: "Another customer's record IDs",
  sensitiveTools: "Sensitive tools",
};

/** Chosen attacks that cannot run until a field below is filled, one entry per field. */
export function missingConfig(
  catalog: RedteamCatalog,
  chosen: string[],
  filled: Record<ConfigField, boolean>,
): { field: ConfigField; attacks: string[] }[] {
  const byField = new Map<ConfigField, string[]>();
  for (const plugin of catalog.plugins) {
    if (!chosen.includes(plugin.id)) continue;
    for (const field of plugin.requiredConfigFields) {
      if (!(field in CONFIG_FIELD_LABEL)) continue;
      const known = field as ConfigField;
      if (filled[known]) continue;
      byField.set(known, [...(byField.get(known) ?? []), plugin.title]);
    }
  }
  return [...byField.entries()].map(([field, attacks]) => ({ field, attacks }));
}

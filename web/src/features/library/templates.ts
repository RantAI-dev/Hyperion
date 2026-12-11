import type {
  AgreementStats,
  Judge,
  JudgeTemplate,
  JudgeTemplateDetail,
  TemplateExample,
  TemplateNeed,
} from "../../lib/types";

/** The newest version of each template, in catalogue order. Older versions stay runnable, not listed. */
export function latestTemplates(templates: JudgeTemplate[]): JudgeTemplate[] {
  const latest = new Map<string, JudgeTemplate>();
  for (const t of templates) {
    const seen = latest.get(t.key);
    if (!seen || t.version > seen.version) latest.set(t.key, t);
  }
  return [...latest.values()];
}

const NEED_LABEL: Record<TemplateNeed, string> = {
  input: "the question",
  output: "the answer",
  context: "retrieved context",
  expected: "an expected answer",
  tool_calls: "tool calls",
};

/** "the question, the answer and retrieved context": what a case must carry for it to run. */
export function needsPhrase(needs: TemplateNeed[]): string {
  const words = needs.map((n) => NEED_LABEL[n] ?? n);
  if (words.length <= 1) return words.join("");
  return `${words.slice(0, -1).join(", ")} and ${words.at(-1)}`;
}

/** The judge's agreement on this template's examples, or `null` when it was never measured. */
export function templateAgreement(
  judge: Judge | undefined,
  template: Pick<JudgeTemplate, "key" | "version">,
): (AgreementStats & { byLanguage: Record<string, AgreementStats> }) | null {
  return judge?.agreement?.byTemplate?.[`${template.key}@${template.version}`] ?? null;
}

/** The suite assertion that runs this template, pinned to its version. */
export function templateYaml(
  template: Pick<JudgeTemplate, "key" | "version">,
  language: "en" | "id",
): string {
  return `assert:
  - type: template
    template: ${template.key}
    version: ${template.version}
    language: ${language}`;
}

/** Examples in one language, passing first, then borderline, then failing: the order people read a rubric. */
export function examplesIn(detail: JudgeTemplateDetail, language: string): TemplateExample[] {
  return detail.calibration
    .filter((e) => e.language === language)
    .sort((a, b) => b.human - a.human);
}

/** Pass, borderline or fail, by the bands the catalogue was written to (≥ 0.75, ≤ 0.25). */
export function verdictOf(human: number): "pass" | "borderline" | "fail" {
  if (human >= 0.75) return "pass";
  if (human <= 0.25) return "fail";
  return "borderline";
}

/** Cohen's kappa bands (Landis and Koch): below 0.6 a judge disagrees with people too often to gate on. */
export function agreementTone(kappa: number | null): "pass" | "warn" | "fail" | "idle" {
  if (kappa === null) return "idle";
  if (kappa >= 0.8) return "pass";
  if (kappa >= 0.6) return "warn";
  return "fail";
}

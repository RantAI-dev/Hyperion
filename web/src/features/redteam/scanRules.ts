import type { RedteamCatalog } from "../../lib/types";

/** A list a person reads: "A", "A or B", "A, B or C"; pass "and" for "A, B and C". */
export function joinList(items: string[], word: "or" | "and" = "or"): string {
  if (items.length <= 1) return items.join("");
  return `${items.slice(0, -1).join(", ")} ${word} ${items[items.length - 1]}`;
}

/**
 * Each chosen machine-translated language with the chosen strategies it cannot use. The server
 * refuses these pairs; the form names them first so Start is never a guess.
 */
export function translationConflicts(
  catalog: RedteamCatalog,
  strategies: string[],
  languages: string[],
): { language: string; strategies: string[] }[] {
  const blocked = catalog.strategies.filter(
    (s) => strategies.includes(s.id) && !s.worksMachineTranslated,
  );
  if (blocked.length === 0) return [];
  return catalog.languages
    .filter((l) => languages.includes(l.id) && l.isMachineTranslated)
    .map((l) => ({ language: l.title, strategies: blocked.map((s) => s.title) }));
}

/**
 * What in the chosen scan needs the project's judge model: adaptive strategies use it as the
 * attacker, and machine-translated languages use it to translate. Empty when nothing does.
 */
export function judgeUses(
  catalog: RedteamCatalog,
  strategies: string[],
  languages: string[],
): string[] {
  return [
    ...catalog.strategies.filter((s) => strategies.includes(s.id) && s.isAdaptive),
    ...catalog.languages.filter((l) => languages.includes(l.id) && l.isMachineTranslated),
  ].map((x) => x.title);
}

/**
 * About how many attacks the scan sends. A static strategy sends `perKind` sampled attacks for
 * each kind and language; an adaptive one is a single conversation per kind and language, since
 * the attacker model writes the messages instead of sampling the corpus.
 */
export function attackCount(
  catalog: RedteamCatalog,
  plugins: string[],
  strategies: string[],
  languages: string[],
  perKind: number,
): number {
  const chosen = catalog.strategies.filter((s) => strategies.includes(s.id));
  const perLanguage = chosen.reduce((sum, s) => sum + (s.isAdaptive ? 1 : perKind), 0);
  return plugins.length * languages.length * perLanguage;
}

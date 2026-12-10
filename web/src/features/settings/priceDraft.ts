import type { ModelPrice } from "../../lib/types";

/** One editable row: prices are typed in dollars per million tokens, as a provider's price page shows them. */
export interface DraftPrice {
  id: string;
  provider: string;
  modelPrefix: string;
  input: string;
  output: string;
}

let nextId = 0;

/** Micro-dollars to dollars as a price page writes them: 150000 → "0.15", 4000000 → "4.00". */
export function dollars(micro: number): string {
  const exact = String(Number((micro / 1_000_000).toFixed(6)));
  const decimals = exact.split(".")[1]?.length ?? 0;
  return decimals >= 2 ? exact : (micro / 1_000_000).toFixed(2);
}

export function toDraft(price: ModelPrice, isNew = false): DraftPrice {
  nextId += 1;
  return {
    id: `price-${nextId}`,
    provider: price.provider,
    modelPrefix: price.modelPrefix,
    input: isNew ? "" : dollars(price.inputMicroUsdPerMtok),
    output: isNew ? "" : dollars(price.outputMicroUsdPerMtok),
  };
}

const DOLLARS = /^\d+(\.\d{1,6})?$/;

export function fromDraft(row: DraftPrice): ModelPrice {
  return {
    provider: row.provider.trim(),
    modelPrefix: row.modelPrefix.trim(),
    inputMicroUsdPerMtok: Math.round(Number(row.input.trim()) * 1_000_000),
    outputMicroUsdPerMtok: Math.round(Number(row.output.trim()) * 1_000_000),
  };
}

/** Why this row cannot be saved yet, naming it as a person sees it; `null` when it can. */
export function draftProblem(row: DraftPrice, earlier: readonly DraftPrice[]): string | null {
  const name = row.modelPrefix.trim() || "A new row";
  if (row.provider.trim() === "") return `${name} needs a provider.`;
  if (row.modelPrefix.trim() === "") return "A row needs the start of a model name.";
  if (!DOLLARS.test(row.input.trim()) || !DOLLARS.test(row.output.trim()))
    return `${name} needs input and output prices in dollars, such as 0.15.`;
  const key = `${row.provider.trim()}\u0000${row.modelPrefix.trim()}`;
  if (earlier.some((e) => `${e.provider.trim()}\u0000${e.modelPrefix.trim()}` === key))
    return `${row.provider.trim()} lists ${name} twice.`;
  return null;
}

import type { Span } from "../../lib/types";

/** The prompt filter a link from a prompt version carries: `?promptKey=…&promptVersion=…`. */
export function promptFilter(search: Record<string, unknown>): {
  promptKey: string | undefined;
  promptVersion: number | undefined;
} {
  const key =
    typeof search.promptKey === "string" && search.promptKey ? search.promptKey : undefined;
  const raw = search.promptVersion;
  const version =
    typeof raw === "number" && Number.isInteger(raw) && raw > 0
      ? raw
      : typeof raw === "string" && /^[1-9]\d*$/.test(raw)
        ? Number(raw)
        : undefined;
  // A version alone means nothing to the API, which refuses it.
  return { promptKey: key, promptVersion: key ? version : undefined };
}

/** The prompts a trace's spans sent, each key and version once, in the order the spans started. */
export function promptsOf(spans: Span[]): { key: string; version: number | null }[] {
  const seen = new Map<string, { key: string; version: number | null }>();
  for (const span of spans) {
    if (!span.promptKey) continue;
    const id = `${span.promptKey}@${span.promptVersion ?? ""}`;
    if (!seen.has(id)) seen.set(id, { key: span.promptKey, version: span.promptVersion });
  }
  return [...seen.values()];
}

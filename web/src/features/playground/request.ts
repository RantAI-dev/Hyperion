import type { ChatMessage } from "../../lib/types";

export interface VarRow {
  name: string;
  value: string;
}

/** Messages worth sending: blank turns are dropped so an empty draft row never reaches the agent. */
export function messagesToSend(messages: ChatMessage[]): ChatMessage[] {
  return messages.filter((m) => m.content.trim() !== "");
}

/** A request can run once it has at least one non-empty user turn. */
export function canRun(messages: ChatMessage[]): boolean {
  return messagesToSend(messages).some((m) => m.role === "user");
}

/** Variable rows as the API's `vars` object; rows without a name are skipped, later names win. */
export function varsOf(rows: VarRow[]): Record<string, string> {
  const vars: Record<string, string> = {};
  for (const row of rows) {
    const name = row.name.trim();
    if (name) vars[name] = row.value;
  }
  return vars;
}

/** A case key from the first user turn: lower kebab-case, at most 48 characters, never empty. */
export function caseKeyFrom(messages: ChatMessage[]): string {
  const first = messages.find((m) => m.role === "user")?.content ?? "";
  const key = first
    .normalize("NFKD")
    .replace(/[̀-ͯ]/g, "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 48)
    .replace(/-+$/g, "");
  return key || "playground-case";
}

/** A single user turn is stored as plain text, the way suites written by hand usually are. */
export function caseInputOf(messages: ChatMessage[]): string | ChatMessage[] {
  const sent = messagesToSend(messages);
  const only = sent[0];
  return sent.length === 1 && only?.role === "user" ? only.content : sent;
}

import type { Span } from "./types";

export interface SpanRow {
  span: Span;
  depth: number;
  /** Start and length as fractions of the whole trace, for drawing the bar. */
  offset: number;
  width: number;
}

/**
 * Spans in reading order: each parent followed by its children, children by start time. A span
 * whose parent is missing (sampled out, or still arriving) is shown as a root rather than dropped.
 */
export function spanRows(spans: Span[]): SpanRow[] {
  const ids = new Set(spans.map((s) => s.spanId));
  const children = new Map<string | null, Span[]>();
  for (const s of spans) {
    const parent = s.parentSpanId && ids.has(s.parentSpanId) ? s.parentSpanId : null;
    const list = children.get(parent) ?? [];
    list.push(s);
    children.set(parent, list);
  }
  for (const list of children.values()) {
    list.sort((a, b) => Date.parse(a.startedAt) - Date.parse(b.startedAt));
  }

  const starts = spans.map((s) => Date.parse(s.startedAt)).filter((n) => !Number.isNaN(n));
  const begin = starts.length > 0 ? Math.min(...starts) : 0;
  const end = spans.reduce((max, s) => {
    const start = Date.parse(s.startedAt);
    return Number.isNaN(start) ? max : Math.max(max, start + (s.durationMs ?? 0));
  }, begin);
  const total = Math.max(end - begin, 1);

  const rows: SpanRow[] = [];
  const seen = new Set<string>();
  const visit = (parent: string | null, depth: number) => {
    for (const span of children.get(parent) ?? []) {
      // A cycle in parent ids is malformed input; showing each span once keeps the view finite.
      if (seen.has(span.spanId)) continue;
      seen.add(span.spanId);
      const start = Date.parse(span.startedAt);
      const offset = Number.isNaN(start) ? 0 : (start - begin) / total;
      const width = Math.max((span.durationMs ?? 0) / total, 0.004);
      rows.push({ span, depth, offset, width: Math.min(width, 1 - offset) });
      visit(span.spanId, depth + 1);
    }
  };
  visit(null, 0);
  // Spans only reachable through a cycle never hang off a root; list them flat at the end.
  for (const span of spans) {
    if (!seen.has(span.spanId)) rows.push({ span, depth: 0, offset: 0, width: 0.004 });
  }
  return rows;
}

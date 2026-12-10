import { ms } from "../../lib/format";
import type { Span } from "../../lib/types";

export interface Row {
  span: Span;
  depth: number;
}

/** Depth-first order of a flat span list. Spans whose parent is missing become roots. */
export function treeRows(spans: Span[]): Row[] {
  const ids = new Set(spans.map((s) => s.spanId));
  const children = new Map<string | null, Span[]>();
  for (const s of spans) {
    const parent = s.parentSpanId && ids.has(s.parentSpanId) ? s.parentSpanId : null;
    const list = children.get(parent) ?? [];
    list.push(s);
    children.set(parent, list);
  }
  for (const list of children.values()) list.sort((a, b) => a.startedAt.localeCompare(b.startedAt));
  const rows: Row[] = [];
  const visit = (parent: string | null, depth: number) => {
    for (const s of children.get(parent) ?? []) {
      rows.push({ span: s, depth });
      visit(s.spanId, depth + 1);
    }
  };
  visit(null, 0);
  return rows;
}

// OpenTelemetry GenAI `gen_ai.operation.name` values, plus the span kinds older exporters send.
const KIND_LABEL: Record<string, string> = {
  llm: "Model",
  chat: "Model",
  text_completion: "Model",
  generate_content: "Model",
  tool: "Tool",
  execute_tool: "Tool",
  retrieval: "Retrieval",
  embeddings: "Embedding",
  agent: "Agent",
  invoke_agent: "Agent",
  create_agent: "Agent",
};

export function spanKindLabel(s: Span): string {
  return KIND_LABEL[s.operation ?? ""] ?? KIND_LABEL[s.kind] ?? "Step";
}

/**
 * The span timeline. Each bar sits on the trace's own time axis, so a slow tool call is visible as
 * a long bar before anyone reads a number.
 */
export function Waterfall({
  spans,
  selected,
  onSelect,
}: {
  spans: Span[];
  selected: string | null;
  onSelect: (spanId: string) => void;
}) {
  const rows = treeRows(spans);
  const starts = spans.map((s) => Date.parse(s.startedAt));
  const ends = spans.map((s) =>
    s.endedAt ? Date.parse(s.endedAt) : Date.parse(s.startedAt) + (s.durationMs ?? 0),
  );
  const t0 = Math.min(...starts);
  const total = Math.max(1, Math.max(...ends) - t0);
  return (
    <section className="waterfall" aria-label="Steps in this trace">
      <div className="waterfall-axis" aria-hidden="true">
        <span>0</span>
        <span>{ms(total / 2)}</span>
        <span>{ms(total)}</span>
      </div>
      {rows.map(({ span, depth }) => {
        const start = Date.parse(span.startedAt) - t0;
        const duration = span.durationMs ?? 0;
        const left = (start / total) * 100;
        const width = Math.max(0.4, (duration / total) * 100);
        return (
          <button
            key={span.spanId}
            type="button"
            aria-pressed={selected === span.spanId}
            className="waterfall-row"
            data-status={span.status}
            onClick={() => onSelect(span.spanId)}
          >
            <span className="waterfall-name" style={{ paddingLeft: `${depth * 0.875}rem` }}>
              <span className="waterfall-kind">{spanKindLabel(span)}</span>
              <span className="waterfall-label">{span.name}</span>
            </span>
            <span className="waterfall-track">
              <span className="waterfall-bar" style={{ left: `${left}%`, width: `${width}%` }} />
            </span>
            <span className="waterfall-ms">{ms(duration)}</span>
          </button>
        );
      })}
    </section>
  );
}

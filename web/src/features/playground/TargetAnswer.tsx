import { Link } from "@tanstack/react-router";
import { count, ms, usd } from "../../lib/format";
import type { TargetOutput } from "../../lib/types";

/** What an agent answered, with what it cost: the shared view for the playground and replays. */
export function TargetAnswer({
  output,
  projectId,
  label,
}: {
  output: TargetOutput;
  projectId: string;
  /** Names the answer when two are shown side by side, such as "v9". */
  label?: string;
}) {
  return (
    <section className="answer" aria-label={label ? `Answer from ${label}` : "Answer"}>
      <p className="answer-meta">
        {label ? <strong>{label}</strong> : null}
        <span>{ms(output.latencyMs)}</span>
        <span>
          {count(output.tokens.input)} in, {count(output.tokens.output)} out tokens
        </span>
        <span>{output.costMicroUsd === null ? "Cost unknown" : usd(output.costMicroUsd)}</span>
        {output.traceId ? (
          <Link to={`/p/${projectId}/traces/${output.traceId}`}>Open its trace</Link>
        ) : null}
      </p>
      {output.text ? (
        <div className="answer-text">{output.text}</div>
      ) : (
        <p className="faint">The agent answered with no text.</p>
      )}
      {output.toolCalls.length > 0 ? (
        <div className="io">
          <h3>Tool calls, in order</h3>
          <ol className="tool-calls">
            {output.toolCalls.map((call, i) => (
              // Calls have no id of their own; the order is what the agent did.
              // biome-ignore lint/suspicious/noArrayIndexKey: the list is never reordered.
              <li key={i}>
                <span className="data">
                  {i + 1}. {call.name}
                </span>
                <pre className="code">{JSON.stringify(call.arguments, null, 2)}</pre>
              </li>
            ))}
          </ol>
        </div>
      ) : null}
      {output.retrievedContext.length > 0 ? (
        <details className="disclosure">
          <summary>Retrieved context ({output.retrievedContext.length})</summary>
          <ol className="plain-list context-list">
            {output.retrievedContext.map((c, i) => (
              // biome-ignore lint/suspicious/noArrayIndexKey: passages repeat and never reorder.
              <li key={i}>{c}</li>
            ))}
          </ol>
        </details>
      ) : null}
      <details className="disclosure">
        <summary>Raw response</summary>
        <pre className="code">{JSON.stringify(output.raw, null, 2)}</pre>
      </details>
    </section>
  );
}

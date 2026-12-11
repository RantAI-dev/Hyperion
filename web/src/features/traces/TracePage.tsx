import { useQuery } from "@tanstack/react-query";
import { Link, useParams } from "@tanstack/react-router";
import { ThumbsDown, ThumbsUp } from "lucide-react";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Mark, PassMark } from "../../components/Mark";
import { PageHead, Section } from "../../components/Page";
import { api } from "../../lib/api";
import { ago, cost, count, ms, usd, when } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import { useMe } from "../../lib/session";
import type { Span, TraceDetail } from "../../lib/types";
import { promptsOf } from "./prompts";
import { ReplayDialog } from "./ReplayDialog";
import { TraceToCaseDialog } from "./TraceToCaseDialog";
import { spanKindLabel, Waterfall } from "./Waterfall";

export function TracePage() {
  const projectId = useProjectId();
  const { traceId } = useParams({ strict: false }) as { traceId: string };
  const base = `/p/${projectId}`;
  const [selected, setSelected] = useState<string | null>(null);
  const [isAdding, setAdding] = useState(false);
  const [isReplaying, setReplaying] = useState(false);
  const me = useMe();
  const trace = useQuery({
    queryKey: ["trace", projectId, traceId],
    queryFn: () => api.get<TraceDetail>(`/v1/projects/${projectId}/traces/${traceId}`),
  });
  useTopbar([{ label: "Traces", to: `${base}/traces` }, { label: trace.data?.name || "Trace" }]);

  if (trace.isPending) return <SkeletonRows rows={10} />;
  if (trace.isError) return <ErrorCallout error={trace.error} retry={() => trace.refetch()} />;
  const t = trace.data;
  const prompts = promptsOf(t.spans);
  const span =
    t.spans.find((s) => s.spanId === selected) ??
    t.spans.find((s) => !s.parentSpanId) ??
    t.spans[0];

  return (
    <>
      <PageHead
        title={t.name || "Untitled trace"}
        description={
          <>
            {when(t.startedAt)}, {ms(t.durationMs)}, {count(t.tokensInput + t.tokensOutput)} tokens,{" "}
            {t.costMicroUsd === null ? "cost unknown" : cost(t.costMicroUsd, t.isCostPartial)}
            {(t.costMicroUsd === null || t.isCostPartial) && me.data?.user.isInstanceAdmin ? (
              <>
                {" "}
                (
                <Link to={`${base}/settings`} search={{ tab: "prices" }}>
                  price {t.model ?? "the model"}
                </Link>
                )
              </>
            ) : null}
            {t.status === "error" ? (
              <>
                {" "}
                <Mark tone="fail">Error</Mark>
              </>
            ) : null}
          </>
        }
        actions={
          <>
            <button type="button" className="btn" onClick={() => setReplaying(true)}>
              Replay on a version
            </button>
            <button type="button" className="btn btn-primary" onClick={() => setAdding(true)}>
              Add to a suite
            </button>
          </>
        }
      />
      <dl className="facts facts-inline">
        <dt>Agent</dt>
        <dd className="data">
          {t.targetKey ?? "Not set"}
          {t.targetVersion !== null ? ` v${t.targetVersion}` : ""}
        </dd>
        {t.model ? (
          <>
            <dt>Model</dt>
            <dd className="data">{t.model}</dd>
          </>
        ) : null}
        {prompts.length > 0 ? (
          <>
            <dt>{prompts.length === 1 ? "Prompt" : "Prompts"}</dt>
            <dd>
              {prompts.map((pr, n) => (
                <span key={`${pr.key}@${pr.version ?? "any"}`}>
                  {n > 0 ? ", " : ""}
                  <PromptRef base={base} promptKey={pr.key} version={pr.version} />
                </span>
              ))}
            </dd>
          </>
        ) : null}
        {t.sessionId ? (
          <>
            <dt>Conversation</dt>
            <dd>
              <Link to={`${base}/sessions/${encodeURIComponent(t.sessionId)}`} className="data">
                {t.sessionId}
              </Link>
            </dd>
          </>
        ) : null}
        {t.externalUserId ? (
          <>
            <dt>User</dt>
            <dd className="data">{t.externalUserId}</dd>
          </>
        ) : null}
        {t.environment ? (
          <>
            <dt>Environment</dt>
            <dd>{t.environment}</dd>
          </>
        ) : null}
        {t.runId ? (
          <>
            <dt>Test run</dt>
            <dd>
              <Link to={`${base}/runs/${t.runId}`}>Open the run</Link>
            </dd>
          </>
        ) : null}
        <dt>Trace ID</dt>
        <dd className="data">{t.traceId}</dd>
      </dl>
      {t.spans.length === 0 ? (
        <Empty title="No steps recorded">The trace arrived without spans.</Empty>
      ) : (
        <div className="split split-trace">
          <Waterfall spans={t.spans} selected={span?.spanId ?? null} onSelect={setSelected} />
          {span ? <SpanDetail span={span} base={base} /> : null}
        </div>
      )}
      <div className="split">
        <Section
          title="Scores"
          description="Online evaluators and test runs that scored this trace."
        >
          {t.scores.length === 0 ? (
            <p className="faint">
              Not scored. Add a scorer under{" "}
              <Link to={`${base}/monitors`} search={{ tab: "scoring" }}>
                Monitors
              </Link>{" "}
              to score a sample of production traces.
            </p>
          ) : (
            <table className="table">
              <tbody>
                {t.scores.map((s) => (
                  <tr key={s.id}>
                    <td className="data">{s.metric}</td>
                    <td className="num">{s.value.toFixed(2)}</td>
                    <td>
                      <PassMark isPassed={s.isPassed} />
                    </td>
                    <td className="muted">{s.reason}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          )}
        </Section>
        <Section title="User feedback">
          {t.feedback.length === 0 ? (
            <p className="faint">
              None. Send thumbs up or down from your product with{" "}
              <code>POST /v1/projects/…/feedback</code>.
            </p>
          ) : (
            <ul className="plain-list feedback-list">
              {t.feedback.map((f) => (
                <li key={f.id}>
                  {f.value === 1 ? (
                    <ThumbsUp size={14} aria-label="Helpful" />
                  ) : (
                    <ThumbsDown size={14} aria-label="Not helpful" />
                  )}
                  <span>{f.comment || <span className="faint">No comment</span>}</span>
                  <span className="faint">{ago(f.createdAt)}</span>
                </li>
              ))}
            </ul>
          )}
        </Section>
      </div>
      {isReplaying ? (
        <ReplayDialog projectId={projectId} trace={t} onClose={() => setReplaying(false)} />
      ) : null}
      {isAdding ? (
        <TraceToCaseDialog projectId={projectId} trace={t} onClose={() => setAdding(false)} />
      ) : null}
    </>
  );
}

function PromptRef({
  base,
  promptKey,
  version,
}: {
  base: string;
  promptKey: string;
  version: number | null;
}) {
  return (
    <Link to={`${base}/prompts/${encodeURIComponent(promptKey)}`} className="data">
      {promptKey}
      {version !== null ? ` v${version}` : ""}
    </Link>
  );
}

function SpanDetail({ span, base }: { span: Span; base: string }) {
  const attributes = Object.entries(span.attributes);
  return (
    <section className="span-detail" aria-label={`Step ${span.name}`}>
      <header className="span-head">
        <h2>{span.name}</h2>
        <p className="muted">
          {spanKindLabel(span)}, {ms(span.durationMs)}
          {span.model ? `, ${span.model}` : ""}
          {span.tokensInput + span.tokensOutput > 0
            ? `, ${count(span.tokensInput)} in / ${count(span.tokensOutput)} out tokens, ${usd(span.costMicroUsd)}`
            : ""}
        </p>
        {span.promptKey ? (
          <p className="muted">
            Sent prompt{" "}
            <PromptRef base={base} promptKey={span.promptKey} version={span.promptVersion} />
          </p>
        ) : null}
        {span.status === "error" ? (
          <p>
            <Mark tone="fail">Error</Mark> {span.statusMessage}
          </p>
        ) : null}
      </header>
      {span.input ? (
        <div className="io">
          <h3>Input</h3>
          <pre className="code">{span.input}</pre>
        </div>
      ) : null}
      {span.output ? (
        <div className="io">
          <h3>Output</h3>
          <pre className="code">{span.output}</pre>
        </div>
      ) : null}
      {attributes.length > 0 ? (
        <details className="disclosure">
          <summary>Attributes ({attributes.length})</summary>
          <dl className="facts">
            {attributes.map(([k, v]) => (
              <div key={k} style={{ display: "contents" }}>
                <dt className="data">{k}</dt>
                <dd className="data">{typeof v === "string" ? v : JSON.stringify(v)}</dd>
              </div>
            ))}
          </dl>
        </details>
      ) : null}
    </section>
  );
}

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useParams } from "@tanstack/react-router";
import { ChevronDown, ChevronRight, Download } from "lucide-react";
import { Fragment, useMemo, useState } from "react";
import { useTopbar } from "../../app/Shell";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Interval } from "../../components/Interval";
import { GateMark, Mark, PassMark, RunStatusMark } from "../../components/Mark";
import { PageHead, Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { ago, cost, direction, ms, pct, pp, usd, when } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { CaseChange, ComparisonReport, Run, Trial } from "../../lib/types";
import { triggerLabel } from "./RunsTable";
import { SimulatedTranscript } from "./SimulatedTranscript";

export function RunPage() {
  const projectId = useProjectId();
  const { runId } = useParams({ strict: false }) as { runId: string };
  const base = `/p/${projectId}`;
  const client = useQueryClient();
  const toast = useToast();
  const run = useQuery({
    queryKey: ["run", runId],
    queryFn: () => api.get<Run>(`/v1/projects/${projectId}/runs/${runId}`),
    refetchInterval: (q) => (q.state.data && !isTerminal(q.state.data.status) ? 2000 : false),
  });
  const isDone = run.data ? isTerminal(run.data.status) : false;
  const trials = useQuery({
    queryKey: ["run-trials", runId, isDone],
    queryFn: () => api.get<{ data: Trial[] }>(`/v1/projects/${projectId}/runs/${runId}/trials`),
    enabled: Boolean(run.data),
    refetchInterval: isDone ? false : 4000,
  });
  const cancel = useMutation({
    mutationFn: () => api.post(`/v1/projects/${projectId}/runs/${runId}/cancel`),
    onSuccess: () => {
      toast("Run cancelled.");
      client.invalidateQueries({ queryKey: ["run", runId] });
    },
    onError: (e) => toast(e.message, "error"),
  });

  useTopbar(
    [{ label: "Runs", to: `${base}/runs` }, { label: run.data ? `${run.data.suite.name}` : "Run" }],
    run.data && isDone ? (
      <a
        className="btn btn-sm btn-ghost"
        href={`/v1/projects/${projectId}/runs/${runId}/report.html`}
        download
      >
        <Download size={14} /> Report
      </a>
    ) : null,
  );

  if (run.isPending) return <SkeletonRows rows={8} />;
  if (run.isError) return <ErrorCallout error={run.error} retry={() => run.refetch()} />;
  const r = run.data;
  const s = r.summary;

  return (
    <>
      <PageHead
        title={
          <>
            {r.suite.name}{" "}
            <span className="muted" style={{ fontWeight: 500 }}>
              on {r.target.name}
              {r.targetVersion ? ` v${r.targetVersion.version}` : ""}
            </span>
          </>
        }
        description={
          <span
            style={{
              display: "inline-flex",
              gap: "var(--s-3)",
              flexWrap: "wrap",
              alignItems: "center",
            }}
          >
            <RunStatusMark status={r.status} />
            <span>{r.isRedteam ? "Red-team scan" : triggerLabel(r.trigger)}</span>
            <span className="faint">{ago(r.createdAt)}</span>
          </span>
        }
        actions={
          !isDone ? (
            <button
              type="button"
              className="btn btn-danger"
              onClick={() => cancel.mutate()}
              disabled={cancel.isPending}
            >
              Cancel run
            </button>
          ) : null
        }
      />

      {!isDone ? <Progress run={r} /> : null}
      {r.error ? <ErrorCallout error={new ApiError(0, r.error)} /> : null}

      <div className="split">
        <div style={{ display: "grid", gap: "var(--s-5)", minWidth: 0 }}>
          {r.gateResult ? <GatePanel run={r} /> : null}
          {r.comparison ? (
            <ComparisonPanel comparison={r.comparison} baseRunId={r.baselineRunId} base={base} />
          ) : null}
          <Section
            title="Cases"
            description="Each case ran once per trial. Open a case to see what the agent said and why each check passed or failed."
          >
            {trials.isPending ? (
              <SkeletonRows rows={6} />
            ) : trials.isError ? (
              <ErrorCallout error={trials.error} retry={() => trials.refetch()} />
            ) : (
              <CasesTable trials={trials.data.data} comparison={r.comparison} />
            )}
          </Section>
        </div>
        <aside className="panel">
          <div className="panel-head">
            <h3>Measurements</h3>
          </div>
          <div className="panel-body">
            <dl className="facts">
              <dt>Pass rate</dt>
              <dd>
                <Interval value={s?.passRate} low={s?.ciLow} high={s?.ciHigh} width={72} />
              </dd>
              <dt>Cases passed</dt>
              <dd>{s ? `${s.casesPassed} of ${s.cases}` : "—"}</dd>
              <dt>Trials passed</dt>
              <dd>{s ? `${s.trialsPassed} of ${s.trials}` : "—"}</dd>
              <dt>Errors</dt>
              <dd>{s ? s.errors : "—"}</dd>
              <dt>Latency p50</dt>
              <dd>{ms(s?.latencyP50Ms)}</dd>
              <dt>Latency p95</dt>
              <dd>{ms(s?.latencyP95Ms)}</dd>
              <dt>Cost</dt>
              <dd>
                {cost(r.costMicroUsd, r.isCostPartial)}
                {r.budgetMicroUsd ? (
                  <span className="faint"> of {usd(r.budgetMicroUsd)} budget</span>
                ) : null}
              </dd>
              <dt>Estimate</dt>
              <dd>{usd(r.estimatedCostMicroUsd)}</dd>
              <dt>Started</dt>
              <dd>{when(r.startedAt)}</dd>
              <dt>Finished</dt>
              <dd>{when(r.finishedAt)}</dd>
              <dt>Compared with</dt>
              <dd>
                {r.baselineRunId ? (
                  <Link to={`${base}/runs/${r.baselineRunId}`}>previous version's run</Link>
                ) : (
                  <span className="faint">No earlier run</span>
                )}
              </dd>
            </dl>
            {s && s.metricMeans.length > 0 ? (
              <>
                <hr />
                <h3 style={{ fontSize: "var(--text-md)", marginBottom: "var(--s-2)" }}>
                  Metric means
                </h3>
                <dl className="facts">
                  {s.metricMeans.map(([metric, value]) => (
                    <Fragment key={metric}>
                      <dt className="data">{metric}</dt>
                      <dd>{value.toFixed(3)}</dd>
                    </Fragment>
                  ))}
                </dl>
              </>
            ) : null}
          </div>
        </aside>
      </div>
    </>
  );
}

function isTerminal(status: Run["status"]) {
  return status === "succeeded" || status === "failed" || status === "cancelled";
}

function Progress({ run }: { run: Run }) {
  const share = run.progressTotal > 0 ? run.progressDone / run.progressTotal : 0;
  return (
    <div
      className="progress"
      role="progressbar"
      aria-valuemin={0}
      aria-valuemax={run.progressTotal}
      aria-valuenow={run.progressDone}
    >
      <div className="progress-track">
        <div className="progress-fill" style={{ width: `${share * 100}%` }} />
      </div>
      <span className="muted">
        {run.status === "queued"
          ? "Waiting for a worker"
          : `${run.progressDone} of ${run.progressTotal} trials`}
        {run.costMicroUsd !== null && run.costMicroUsd > 0
          ? `, ${cost(run.costMicroUsd, run.isCostPartial)} so far`
          : ""}
      </span>
    </div>
  );
}

function GatePanel({ run }: { run: Run }) {
  const gate = run.gateResult;
  if (!gate) return null;
  return (
    <div className="gate" data-passed={gate.isPassed}>
      <GateMark isPassed={gate.isPassed} />
      {gate.reasons.length > 0 ? (
        <ul>
          {gate.reasons.map((reason) => (
            <li key={`${reason.code}-${reason.message}`}>{reason.message}</li>
          ))}
        </ul>
      ) : (
        <p className="muted">Every threshold held.</p>
      )}
    </div>
  );
}

const CHANGE_LABEL: Record<CaseChange, string> = {
  regressed: "Got worse",
  improved: "Got better",
  added: "New case",
  removed: "Removed",
  unchanged: "Unchanged",
};

function ComparisonPanel({
  comparison,
  baseRunId,
  base,
}: {
  comparison: ComparisonReport;
  baseRunId: string | null;
  base: string;
}) {
  const moved = comparison.cases.filter((c) => c.change !== "unchanged");
  return (
    <Section
      title="Compared with the previous version"
      description={
        <>
          Pass rate{" "}
          <span className="delta" data-dir={direction(comparison.passRateDelta)}>
            {pp(comparison.passRateDelta)}
          </span>
          , {comparison.regressed} worse, {comparison.improved} better, cost{" "}
          {comparison.costDeltaMicroUsd === null
            ? "—"
            : `${comparison.costDeltaMicroUsd >= 0 ? "+" : "−"}${usd(
                Math.abs(comparison.costDeltaMicroUsd),
              )}`}
          , p95 latency {comparison.latencyP95DeltaMs >= 0 ? "+" : "−"}
          {ms(Math.abs(comparison.latencyP95DeltaMs))}.
        </>
      }
      actions={
        baseRunId ? (
          <Link to={`${base}/runs/${baseRunId}`} className="btn btn-sm btn-ghost">
            Open previous run
          </Link>
        ) : null
      }
    >
      {moved.length === 0 ? (
        <p className="muted">No case changed outcome.</p>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Case</th>
                <th>Change</th>
                <th className="num">Before</th>
                <th className="num">After</th>
                <th className="num">Delta</th>
                <th>Certainty</th>
              </tr>
            </thead>
            <tbody>
              {moved.map((c) => (
                <tr key={c.caseKey}>
                  <td className="data">{c.caseKey}</td>
                  <td>
                    {c.change === "regressed" ? (
                      <Mark tone="fail">{CHANGE_LABEL[c.change]}</Mark>
                    ) : c.change === "improved" ? (
                      <Mark tone="pass">{CHANGE_LABEL[c.change]}</Mark>
                    ) : (
                      <Mark tone="idle">{CHANGE_LABEL[c.change]}</Mark>
                    )}
                  </td>
                  <td className="num">{pct(c.basePassRate)}</td>
                  <td className="num">{pct(c.headPassRate)}</td>
                  <td className="num">
                    <span className="delta" data-dir={direction(c.delta)}>
                      {pp(c.delta)}
                    </span>
                  </td>
                  <td className={c.isSignificant ? undefined : "faint"}>
                    {c.isSignificant ? "Intervals do not overlap" : "Could be noise"}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Section>
  );
}

interface CaseRow {
  key: string;
  trials: Trial[];
  passed: number;
}

function CasesTable({
  trials,
  comparison,
}: {
  trials: Trial[];
  comparison: ComparisonReport | null;
}) {
  const [open, setOpen] = useState<string | null>(null);
  const [filter, setFilter] = useState<"all" | "failing">("all");
  const rows = useMemo(() => {
    const byCase = new Map<string, CaseRow>();
    for (const t of trials) {
      const row = byCase.get(t.caseKey) ?? { key: t.caseKey, trials: [], passed: 0 };
      row.trials.push(t);
      if (t.isPassed) row.passed += 1;
      byCase.set(t.caseKey, row);
    }
    return [...byCase.values()];
  }, [trials]);
  const changes = new Map(comparison?.cases.map((c) => [c.caseKey, c.change]) ?? []);
  const visible = filter === "failing" ? rows.filter((r) => r.passed < r.trials.length) : rows;

  if (rows.length === 0) return <p className="muted">No trials have finished yet.</p>;
  return (
    <>
      <div className="toolbar" role="radiogroup" aria-label="Show">
        <button
          type="button"
          className="btn btn-sm"
          aria-pressed={filter === "all"}
          onClick={() => setFilter("all")}
        >
          All {rows.length}
        </button>
        <button
          type="button"
          className="btn btn-sm"
          aria-pressed={filter === "failing"}
          onClick={() => setFilter("failing")}
        >
          Failing {rows.filter((r) => r.passed < r.trials.length).length}
        </button>
      </div>
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th className="tight" aria-label="Expand" />
              <th>Case</th>
              <th>Trials passed</th>
              <th>Failed checks</th>
              <th>Change</th>
            </tr>
          </thead>
          <tbody>
            {visible.map((row) => {
              const failedMetrics = [
                ...new Set(
                  row.trials.flatMap((t) =>
                    t.scores.filter((s) => !s.isPassed).map((s) => s.metric),
                  ),
                ),
              ];
              const errored = row.trials.some((t) => t.error);
              const isOpen = open === row.key;
              return (
                <Fragment key={row.key}>
                  <tr data-href onClick={() => setOpen(isOpen ? null : row.key)}>
                    <td className="tight">
                      <button
                        type="button"
                        className="icon-btn"
                        aria-expanded={isOpen}
                        aria-label={`Show trials of ${row.key}`}
                      >
                        {isOpen ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
                      </button>
                    </td>
                    <td className="data">{row.key}</td>
                    <td>
                      <PassMark isPassed={row.passed === row.trials.length} />{" "}
                      <span className="muted">
                        {row.passed} of {row.trials.length}
                      </span>
                    </td>
                    <td>
                      {errored ? (
                        <span className="tag" data-zone="critical">
                          error
                        </span>
                      ) : null}{" "}
                      {failedMetrics.map((m) => (
                        <span key={m} className="tag">
                          {m}
                        </span>
                      ))}
                    </td>
                    <td className="muted">
                      {changes.has(row.key)
                        ? CHANGE_LABEL[changes.get(row.key) ?? "unchanged"]
                        : "—"}
                    </td>
                  </tr>
                  {isOpen ? (
                    <tr className="trial-row">
                      <td colSpan={5}>
                        <div className="trials">
                          {row.trials.map((t) => (
                            <TrialView key={t.id} trial={t} />
                          ))}
                        </div>
                      </td>
                    </tr>
                  ) : null}
                </Fragment>
              );
            })}
          </tbody>
        </table>
      </div>
    </>
  );
}

function TrialView({ trial }: { trial: Trial }) {
  return (
    <article className="trial">
      <header className="trial-head">
        <strong>Trial {trial.index + 1}</strong>
        <PassMark isPassed={trial.isPassed} />
        <span className="faint">{ms(trial.latencyMs)}</span>
        <span className="faint">
          {trial.costMicroUsd === null || trial.judgeCostMicroUsd === null
            ? "—"
            : usd(trial.costMicroUsd + trial.judgeCostMicroUsd)}
        </span>
        {trial.traceId ? (
          <span className="faint data">trace {trial.traceId.slice(0, 12)}</span>
        ) : null}
      </header>
      {trial.error ? <p className="field-error">{trial.error}</p> : null}
      {trial.output?.conversation?.length ? (
        <SimulatedTranscript
          messages={trial.output.conversation}
          end={trial.output.conversationEnd}
          attack={trial.output.attack}
        />
      ) : trial.output ? (
        <>
          <pre className="code">{trial.output.text || "(empty response)"}</pre>
          {trial.output.toolCalls.length > 0 ? (
            <p className="muted" style={{ fontSize: "var(--text-sm)" }}>
              Tools called: {trial.output.toolCalls.map((c) => c.name).join(", ")}
            </p>
          ) : null}
        </>
      ) : null}
      <ul className="scores">
        {trial.scores.map((score) => (
          <li key={score.id}>
            <PassMark isPassed={score.isPassed} />
            <span className="data">{score.metric}</span>
            <span className="faint">{score.value.toFixed(2)}</span>
            <span className="tag">{score.source}</span>
            {score.reason ? <span className="muted">{score.reason}</span> : null}
          </li>
        ))}
      </ul>
    </article>
  );
}

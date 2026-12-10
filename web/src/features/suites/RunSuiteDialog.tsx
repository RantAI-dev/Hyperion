import { useMutation, useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { ApiError, api, idempotencyKey } from "../../lib/api";
import { usd } from "../../lib/format";
import type { Run, Suite, Target } from "../../lib/types";

interface Estimate {
  estimatedCostMicroUsd: number;
  cases: number;
  trials: number;
}

/** Start a run: pick the agent (fixed for an agent suite), see the cost estimate, then queue it. */
export function RunSuiteDialog({
  projectId,
  suite,
  onClose,
}: {
  projectId: string;
  suite: Suite;
  onClose: () => void;
}) {
  const navigate = useNavigate();
  const [targetId, setTargetId] = useState(suite.targetId ?? "");
  const [trials, setTrials] = useState("");
  const [budget, setBudget] = useState("");
  const base = `/v1/projects/${projectId}`;
  const targets = useQuery({
    queryKey: ["targets-all", projectId],
    queryFn: () => api.get<{ data: Target[] }>(`${base}/targets`, { limit: 200 }),
    enabled: !suite.targetId,
  });
  const body = () => ({
    suiteId: suite.id,
    targetId,
    ...(trials ? { trials: Number(trials) } : {}),
    ...(budget ? { budgetMicroUsd: Math.round(Number(budget) * 1_000_000) } : {}),
  });
  // A dry run is side-effect free, so it is a query: it re-runs whenever the inputs that change the cost change.
  const estimate = useQuery({
    queryKey: ["run-estimate", suite.id, targetId, trials],
    queryFn: () =>
      api.post<Estimate>(`${base}/runs`, {
        suiteId: suite.id,
        targetId,
        ...(trials ? { trials: Number(trials) } : {}),
        isDryRun: true,
      }),
    enabled: Boolean(targetId),
  });
  const start = useMutation({
    mutationFn: () => api.post<Run>(`${base}/runs`, body(), idempotencyKey()),
    onSuccess: (run) => navigate({ to: `/p/${projectId}/runs/${run.id}` }),
  });
  const overBudget =
    start.error instanceof ApiError && start.error.is("budget_exceeded") ? start.error : null;

  return (
    <Dialog
      open
      onClose={onClose}
      title={`Run ${suite.name}`}
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={!targetId || start.isPending}
            data-loading={start.isPending}
            onClick={() => start.mutate()}
          >
            Start run
          </button>
        </>
      }
    >
      <div className="form-grid">
        {suite.targetId ? null : (
          <Field label="Agent">
            {(p) => (
              <select
                {...p}
                className="select"
                value={targetId}
                onChange={(e) => setTargetId(e.target.value)}
              >
                <option value="">Choose an agent</option>
                {(targets.data?.data ?? []).map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
        )}
        <div className="form-row">
          <Field
            label="Trials per case"
            hint="More trials narrow the confidence interval. Empty uses the suite default."
          >
            {(p) => (
              <input
                {...p}
                className="input"
                inputMode="numeric"
                value={trials}
                onChange={(e) => setTrials(e.target.value.replace(/\D/g, ""))}
              />
            )}
          </Field>
          <Field label="Budget (USD)" hint="The run stops before spending more than this.">
            {(p) => (
              <input
                {...p}
                className="input"
                inputMode="decimal"
                placeholder="No limit"
                value={budget}
                onChange={(e) => setBudget(e.target.value)}
              />
            )}
          </Field>
        </div>
        {estimate.data ? (
          <p className="estimate">
            {estimate.data.cases} cases × {estimate.data.trials} trials, about{" "}
            <strong>{usd(estimate.data.estimatedCostMicroUsd)}</strong> in model calls including
            judges.
          </p>
        ) : estimate.error ? (
          <ErrorCallout error={estimate.error} />
        ) : targetId ? (
          <p className="faint">Estimating cost…</p>
        ) : null}
        {overBudget ? (
          <ErrorCallout error={overBudget} />
        ) : start.error ? (
          <ErrorCallout error={start.error} />
        ) : null}
      </div>
    </Dialog>
  );
}

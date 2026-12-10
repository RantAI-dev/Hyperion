import { useMutation, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { api } from "../../lib/api";
import { ago, cost, ms } from "../../lib/format";
import type { Page, Target, TargetOutput, TargetVersion, TraceDetail } from "../../lib/types";
import { TargetAnswer } from "../playground";

/**
 * Sends a production trace's input to another version of its agent, so a fix can be checked against
 * the exact request that went wrong before it ships.
 */
export function ReplayDialog({
  projectId,
  trace,
  onClose,
}: {
  projectId: string;
  trace: TraceDetail;
  onClose: () => void;
}) {
  const targets = useQuery({
    queryKey: ["targets-all", projectId],
    queryFn: () => api.get<{ data: Target[] }>(`/v1/projects/${projectId}/targets`, { limit: 200 }),
  });
  const target = targets.data?.data.find((t) => t.key === trace.targetKey) ?? null;
  const versions = useQuery({
    queryKey: ["versions", target?.id],
    enabled: target !== null,
    queryFn: () =>
      api.get<Page<TargetVersion>>(`/v1/projects/${projectId}/targets/${target?.id}/versions`, {
        limit: 50,
      }),
  });
  const [versionId, setVersionId] = useState("");
  const chosen =
    versions.data?.data.find((v) => v.id === versionId) ?? versions.data?.data[0] ?? null;
  const replay = useMutation({
    mutationFn: (id: string) =>
      api.post<TargetOutput>(`/v1/projects/${projectId}/traces/${trace.traceId}/replay`, {
        targetVersionId: id,
      }),
  });

  return (
    <Dialog
      open
      onClose={onClose}
      title="Replay this trace"
      size="wide"
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Close
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={!chosen || replay.isPending}
            data-loading={replay.isPending}
            onClick={() => chosen && replay.mutate(chosen.id)}
          >
            {replay.isSuccess ? "Replay again" : "Replay"}
          </button>
        </>
      }
    >
      <div className="form-grid">
        {targets.isError ? (
          <ErrorCallout error={targets.error} retry={() => targets.refetch()} />
        ) : null}
        {targets.isSuccess && !target ? (
          <p className="muted">
            This trace names no agent Hyperion knows
            {trace.targetKey ? (
              <>
                {" "}
                (<span className="data">{trace.targetKey}</span>)
              </>
            ) : null}
            . Send <code>hyperion.target.key</code> with your spans, matching an agent's key, to
            replay its traces.
          </p>
        ) : null}
        {target ? (
          <Field
            label={`Version of ${target.name}`}
            hint={`The trace's input goes to this version's configuration. The trace came from ${
              trace.targetVersion !== null ? `v${trace.targetVersion}` : "an unrecorded version"
            }.`}
          >
            {(p) => (
              <select
                {...p}
                className="select"
                value={chosen?.id ?? ""}
                disabled={versions.isPending}
                onChange={(e) => {
                  setVersionId(e.target.value);
                  replay.reset();
                }}
              >
                {versions.isPending ? <option value="">Loading versions…</option> : null}
                {versions.data?.data.map((v) => (
                  <option key={v.id} value={v.id}>
                    v{v.version}
                    {v.label ? `, ${v.label}` : ""} ({ago(v.publishedAt)})
                  </option>
                ))}
              </select>
            )}
          </Field>
        ) : null}
        {versions.isError ? (
          <ErrorCallout error={versions.error} retry={() => versions.refetch()} />
        ) : null}
        {replay.isError ? <ErrorCallout error={replay.error} /> : null}
        <div className="replay-pair">
          <section aria-label="Recorded answer" className="answer">
            <p className="answer-meta">
              <strong>
                Recorded{trace.targetVersion !== null ? `, v${trace.targetVersion}` : ""}
              </strong>
              <span>{ms(trace.durationMs)}</span>
              <span>
                {trace.costMicroUsd === null
                  ? "Cost unknown"
                  : cost(trace.costMicroUsd, trace.isCostPartial)}
              </span>
            </p>
            {trace.output ? (
              <div className="answer-text">{trace.output}</div>
            ) : (
              <p className="faint">The trace recorded no final answer.</p>
            )}
          </section>
          {replay.isPending ? (
            <p className="answer-waiting" aria-live="polite">
              Waiting for v{chosen?.version}. The call gives up after 25 seconds.
            </p>
          ) : replay.data && chosen ? (
            <TargetAnswer
              output={replay.data}
              projectId={projectId}
              label={`Replayed on v${chosen.version}`}
            />
          ) : (
            <p className="answer-waiting">
              The replayed answer appears here, next to the recorded one.
            </p>
          )}
        </div>
      </div>
    </Dialog>
  );
}

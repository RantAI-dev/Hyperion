import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { api } from "../../lib/api";
import { ago, pct, span } from "../../lib/format";
import { usePaged } from "../../lib/hooks";
import type { Judge, OnlineEvaluator } from "../../lib/types";
import { describeAssertion, isJudged } from "../suites";
import { EvaluatorDialog } from "./EvaluatorDialog";
import { filterPhrases } from "./scorerFields";

export function Scoring({ projectId }: { projectId: string }) {
  const client = useQueryClient();
  const toast = useToast();
  const [editing, setEditing] = useState<OnlineEvaluator | "new" | null>(null);
  const path = `/v1/projects/${projectId}/online-evaluators`;
  const evaluators = usePaged<OnlineEvaluator>(["online-evaluators", projectId], path);
  const judges = useQuery({
    queryKey: ["judges", projectId],
    queryFn: () => api.get<{ data: Judge[] }>(`/v1/projects/${projectId}/judges`),
  });
  const toggle = useMutation({
    mutationFn: (e: OnlineEvaluator) => api.patch(`${path}/${e.id}`, { isEnabled: !e.isEnabled }),
    onSuccess: (_, e) => {
      client.invalidateQueries({ queryKey: ["online-evaluators", projectId] });
      toast(e.isEnabled ? "Scoring paused" : "Scoring resumed");
    },
  });
  const judgeName = (e: OnlineEvaluator): string => {
    if (!isJudged(e.assertion.type)) return "Rule, no model";
    if (!e.judgeId) return "Default judge";
    return judges.data?.data.find((j) => j.id === e.judgeId)?.name ?? "Default judge";
  };
  const newButton = (
    <button type="button" className="btn btn-primary" onClick={() => setEditing("new")}>
      New scorer
    </button>
  );
  return (
    <>
      {evaluators.isPending ? (
        <SkeletonRows rows={3} />
      ) : evaluators.isError ? (
        <ErrorCallout error={evaluators.error} retry={() => evaluators.refetch()} />
      ) : evaluators.rows.length === 0 ? (
        <Empty title="No production scoring yet" action={newButton}>
          A scorer runs one check on a sample of finished traces, for example "the answer is in
          Indonesian" on 10% of support-bot traffic. Its results feed the online pass-rate
          objective.
        </Empty>
      ) : (
        <Section
          title="Production scoring"
          description="Each scorer checks a share of the finished traces, or of the conversations gone quiet, that match its conditions. Each one is either always or never in a scorer's sample, so retries score it once."
          actions={newButton}
        >
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Scorer</th>
                  <th>Applies to</th>
                  <th className="num">Sample</th>
                  <th>Scored by</th>
                  <th>Changed</th>
                  <th>
                    <span className="visually-hidden">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {evaluators.rows.map((e) => (
                  <tr key={e.id} data-muted={e.isEnabled ? undefined : true}>
                    <td>
                      <button type="button" className="row-link" onClick={() => setEditing(e)}>
                        {e.name}
                      </button>
                      <div className="faint">{describeAssertion(e.assertion)}</div>
                    </td>
                    <td>
                      <AppliesTo evaluator={e} />
                    </td>
                    <td className="num">{pct(e.sampleRate)}</td>
                    <td className="faint">{judgeName(e)}</td>
                    <td className="faint">{ago(e.updatedAt)}</td>
                    <td className="num">
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        disabled={toggle.isPending}
                        onClick={() => toggle.mutate(e)}
                      >
                        {e.isEnabled ? "Pause" : "Resume"}
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
            <LoadMore
              hasNext={evaluators.hasNextPage}
              isLoading={evaluators.isFetchingNextPage}
              onClick={() => evaluators.fetchNextPage()}
            />
          </div>
          {toggle.error ? <ErrorCallout error={toggle.error} /> : null}
        </Section>
      )}
      {editing ? (
        <EvaluatorDialog
          projectId={projectId}
          existing={editing === "new" ? null : editing}
          judges={judges.data?.data ?? []}
          onClose={() => setEditing(null)}
        />
      ) : null}
    </>
  );
}

/** Each condition stays on one line, so "tagged id-ID" never breaks at its hyphen. */
function AppliesTo({ evaluator }: { evaluator: OnlineEvaluator }) {
  const phrases = filterPhrases(evaluator.filter);
  const isSession = evaluator.scope === "session";
  return (
    <>
      {isSession ? (
        <div>Conversations, after {span(evaluator.sessionIdleMinutes)} quiet</div>
      ) : null}
      {phrases.length === 0 ? (
        isSession ? null : (
          <span className="faint">All traces</span>
        )
      ) : (
        <span className={isSession ? "phrases faint" : "phrases"}>
          {phrases.map((p, i) => (
            <span key={p} className="phrase">
              {p}
              {i < phrases.length - 1 ? ", " : ""}
            </span>
          ))}
        </span>
      )}
    </>
  );
}

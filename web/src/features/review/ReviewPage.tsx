import { useMutation, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { PageHead } from "../../components/Page";
import { api } from "../../lib/api";
import { usePaged, useProjectId } from "../../lib/hooks";
import type { AnnotationQueue } from "../../lib/types";
import { NewQueueDialog } from "./NewQueueDialog";
import { QueueWork } from "./QueueWork";

export function ReviewPage() {
  const projectId = useProjectId();
  const [active, setActive] = useState<AnnotationQueue | null>(null);
  const [isCreating, setCreating] = useState(false);
  useTopbar(
    active
      ? [{ label: "Review", to: `/p/${projectId}/review` }, { label: active.name }]
      : [{ label: "Review" }],
  );
  const client = useQueryClient();
  const queues = usePaged<AnnotationQueue>(
    ["annotation-queues", projectId],
    `/v1/projects/${projectId}/annotation-queues`,
  );
  const createDefault = useMutation({
    mutationFn: () =>
      api.post<AnnotationQueue>(`/v1/projects/${projectId}/annotation-queues`, {
        name: "Production review",
        description: "Answers users marked as unhelpful, and samples flagged by online evaluators.",
        rubric: [
          { key: "correct", label: "The answer is correct", kind: "binary" },
          { key: "helpful", label: "How helpful is it", kind: "scale" },
          {
            key: "failure",
            label: "What went wrong",
            kind: "categorical",
            options: ["Wrong facts", "Ignored policy", "Wrong tool", "Tone", "Language", "Other"],
          },
        ],
      }),
    onSuccess: () => client.invalidateQueries({ queryKey: ["annotation-queues", projectId] }),
  });

  if (active) {
    return <QueueWork projectId={projectId} queue={active} onLeave={() => setActive(null)} />;
  }
  const newButton = (
    <button type="button" className="btn btn-primary" onClick={() => setCreating(true)}>
      New queue
    </button>
  );
  return (
    <>
      <PageHead
        title="Review"
        description="People label answers here. Labels calibrate the judges, and a bad answer becomes a test case in one step."
        actions={newButton}
      />
      {queues.isPending ? (
        <SkeletonRows rows={4} />
      ) : queues.isError ? (
        <ErrorCallout error={queues.error} retry={() => queues.refetch()} />
      ) : queues.rows.length === 0 ? (
        <Empty
          title="No review queues"
          action={
            <button
              type="button"
              className="btn btn-primary"
              data-loading={createDefault.isPending}
              disabled={createDefault.isPending}
              onClick={() => createDefault.mutate()}
            >
              Create the default queue
            </button>
          }
        >
          The default queue collects every thumbs-down from your users and asks three questions:
          correct, helpful, and what went wrong.
          {createDefault.error ? <ErrorCallout error={createDefault.error} /> : null}
        </Empty>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Queue</th>
                <th className="num">Waiting</th>
                <th>Questions</th>
                <th>
                  <span className="visually-hidden">Action</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {queues.rows.map((q) => (
                <tr key={q.id}>
                  <td>
                    <strong>{q.name}</strong>
                    {q.description ? <div className="faint">{q.description}</div> : null}
                  </td>
                  <td className="num">{q.pendingCount ?? "–"}</td>
                  <td className="muted">{q.rubric.map((r) => r.label).join(", ")}</td>
                  <td className="num">
                    <button
                      type="button"
                      className="btn btn-sm"
                      disabled={q.pendingCount === 0}
                      onClick={() => setActive(q)}
                    >
                      Start reviewing
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <LoadMore
            hasNext={queues.hasNextPage}
            isLoading={queues.isFetchingNextPage}
            onClick={() => queues.fetchNextPage()}
          />
        </div>
      )}
      <p className="faint review-note">
        Items arrive from user feedback, online evaluators and failed runs. To send one by hand,
        open a <Link to={`/p/${projectId}/traces`}>trace</Link>.
      </p>
      {isCreating ? (
        <NewQueueDialog projectId={projectId} onClose={() => setCreating(false)} />
      ) : null}
    </>
  );
}

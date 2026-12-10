import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { PageHead } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { api } from "../../lib/api";
import type { AnnotationItem, AnnotationQueue } from "../../lib/types";

type Values = Record<string, string | number | boolean>;

/** One item at a time, claimed from the server so two reviewers never label the same answer. */
export function QueueWork({
  projectId,
  queue,
  onLeave,
}: {
  projectId: string;
  queue: AnnotationQueue;
  onLeave: () => void;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const [values, setValues] = useState<Values>({});
  const [comment, setComment] = useState("");
  const [done, setDone] = useState(0);
  const base = `/v1/projects/${projectId}`;
  const item = useQuery({
    queryKey: ["annotation-next", queue.id, done],
    // 204 (queue empty) resolves to undefined; a query result must not be undefined.
    queryFn: async () =>
      (await api.get<AnnotationItem | undefined>(`${base}/annotation-queues/${queue.id}/next`)) ??
      null,
    gcTime: 0,
  });
  const advance = () => {
    setValues({});
    setComment("");
    setDone((n) => n + 1);
    client.invalidateQueries({ queryKey: ["annotation-queues", projectId] });
  };
  const submit = useMutation({
    mutationFn: (id: string) =>
      api.post(`${base}/annotation-items/${id}/labels`, { values, comment }),
    onSuccess: () => {
      toast("Label saved");
      advance();
    },
  });
  const skip = useMutation({
    mutationFn: (id: string) => api.post(`${base}/annotation-items/${id}/skip`),
    onSuccess: advance,
  });
  const isComplete = queue.rubric.every((r) => values[r.key] !== undefined);

  return (
    <>
      <PageHead
        title={queue.name}
        description={done > 0 ? `${done} reviewed in this sitting.` : queue.description}
        actions={
          <button type="button" className="btn btn-ghost" onClick={onLeave}>
            Back to queues
          </button>
        }
      />
      {item.isPending ? (
        <SkeletonRows rows={8} />
      ) : item.isError ? (
        <ErrorCallout error={item.error} retry={() => item.refetch()} />
      ) : item.data === null ? (
        <Empty
          title="Nothing left to review"
          action={
            <button type="button" className="btn" onClick={onLeave}>
              Back to queues
            </button>
          }
        >
          New items arrive as users give feedback and evaluators flag answers.
        </Empty>
      ) : (
        <div className="review">
          <div className="review-exchange">
            <p className="faint">{item.data.reason}</p>
            <div className="turn-msg" data-role="user">
              <span className="turn-role">Input</span>
              <p>{item.data.input ?? "No input recorded"}</p>
            </div>
            <div className="turn-msg" data-role="assistant">
              <span className="turn-role">Answer</span>
              <p>{item.data.output ?? "No output recorded"}</p>
            </div>
            {item.data.expected ? (
              <div className="turn-msg">
                <span className="turn-role">Expected</span>
                <p>{item.data.expected}</p>
              </div>
            ) : null}
            {item.data.traceId ? (
              <Link to={`/p/${projectId}/traces/${item.data.traceId}`}>Open the full trace</Link>
            ) : null}
          </div>
          <form
            className="review-form form-grid"
            onSubmit={(e) => {
              e.preventDefault();
              if (item.data) submit.mutate(item.data.id);
            }}
          >
            {queue.rubric.map((r) => (
              <fieldset key={r.key} className="fieldset">
                <legend className="field-label">{r.label}</legend>
                <div className="segmented">
                  {(r.kind === "binary"
                    ? [
                        [true, "Yes"],
                        [false, "No"],
                      ]
                    : r.kind === "scale"
                      ? [1, 2, 3, 4, 5].map((n) => [n, String(n)])
                      : (r.options ?? []).map((o) => [o, o])
                  ).map(([value, label]) => (
                    <label
                      key={String(value)}
                      className="segment"
                      data-checked={values[r.key] === value}
                    >
                      <input
                        type="radio"
                        name={r.key}
                        checked={values[r.key] === value}
                        onChange={() =>
                          setValues((v) => ({ ...v, [r.key]: value as string | number | boolean }))
                        }
                      />
                      {label}
                    </label>
                  ))}
                </div>
              </fieldset>
            ))}
            <label className="field">
              <span className="field-label">Note</span>
              <textarea
                className="textarea"
                rows={3}
                placeholder="What a good answer would have said"
                value={comment}
                onChange={(e) => setComment(e.target.value)}
              />
            </label>
            {submit.error ? <ErrorCallout error={submit.error} /> : null}
            {skip.error ? <ErrorCallout error={skip.error} /> : null}
            <div className="form-actions">
              <button
                type="button"
                className="btn btn-ghost"
                disabled={skip.isPending}
                onClick={() => item.data && skip.mutate(item.data.id)}
              >
                Skip
              </button>
              <button
                type="submit"
                className="btn btn-primary"
                disabled={!isComplete || submit.isPending}
                data-loading={submit.isPending}
              >
                Save and next
              </button>
            </div>
          </form>
        </div>
      )}
    </>
  );
}

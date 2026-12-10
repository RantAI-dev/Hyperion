import { useMutation, useQueryClient } from "@tanstack/react-query";
import { X } from "lucide-react";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { ApiError, api } from "../../lib/api";
import type { AnnotationQueue } from "../../lib/types";

type Question = AnnotationQueue["rubric"][number] & { id: string };

const blank = (): Question => ({ id: crypto.randomUUID(), key: "", label: "", kind: "binary" });

export function NewQueueDialog({ projectId, onClose }: { projectId: string; onClose: () => void }) {
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const [questions, setQuestions] = useState<Question[]>([blank()]);
  const set = (id: string, patch: Partial<Question>) =>
    setQuestions((qs) => qs.map((q) => (q.id === id ? { ...q, ...patch } : q)));
  const create = useMutation({
    mutationFn: () =>
      api.post<AnnotationQueue>(`/v1/projects/${projectId}/annotation-queues`, {
        name,
        description,
        rubric: questions.map(({ id: _id, ...q }) => ({
          ...q,
          key:
            q.key ||
            q.label
              .toLowerCase()
              .replace(/[^a-z0-9]+/g, "_")
              .replace(/^_|_$/g, ""),
        })),
      }),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["annotation-queues", projectId] });
      onClose();
    },
  });
  const err = create.error instanceof ApiError ? create.error : null;
  const isValid =
    name.trim() &&
    questions.every(
      (q) => q.label.trim() && (q.kind !== "categorical" || (q.options?.length ?? 0) > 1),
    );
  return (
    <Dialog
      open
      onClose={onClose}
      title="New review queue"
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="queue-form"
            className="btn btn-primary"
            disabled={!isValid || create.isPending}
            data-loading={create.isPending}
          >
            Create queue
          </button>
        </>
      }
    >
      <form
        id="queue-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        {create.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={create.error} />
        ) : null}
        <Field label="Name" error={err?.fieldError("name")}>
          {(p) => (
            <input
              {...p}
              className="input"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <Field label="Description">
          {(p) => (
            <input
              {...p}
              className="input"
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          )}
        </Field>
        <fieldset className="fieldset">
          <legend className="field-label">Questions</legend>
          {questions.map((q) => (
            <div key={q.id} className="question-row">
              <input
                className="input"
                aria-label="Question"
                placeholder="The answer follows the refund policy"
                value={q.label}
                onChange={(e) => set(q.id, { label: e.target.value })}
              />
              <select
                className="select"
                aria-label="Answer type"
                value={q.kind}
                onChange={(e) => set(q.id, { kind: e.target.value as Question["kind"] })}
              >
                <option value="binary">Yes or no</option>
                <option value="scale">1 to 5</option>
                <option value="categorical">One of a list</option>
              </select>
              {q.kind === "categorical" ? (
                <input
                  className="input"
                  aria-label="Choices, comma separated"
                  placeholder="Wrong facts, Tone, Other"
                  value={(q.options ?? []).join(", ")}
                  onChange={(e) =>
                    set(q.id, {
                      options: e.target.value
                        .split(",")
                        .map((s) => s.trim())
                        .filter(Boolean),
                    })
                  }
                />
              ) : null}
              <button
                type="button"
                className="icon-btn"
                aria-label="Remove question"
                disabled={questions.length === 1}
                onClick={() => setQuestions((qs) => qs.filter((x) => x.id !== q.id))}
              >
                <X size={14} />
              </button>
            </div>
          ))}
          <div>
            <button
              type="button"
              className="btn btn-sm"
              onClick={() => setQuestions((qs) => [...qs, blank()])}
            >
              Add question
            </button>
          </div>
        </fieldset>
      </form>
    </Dialog>
  );
}

import { useMutation, useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { ApiError, api } from "../../lib/api";
import type { Assertion, Case, Suite, TraceDetail } from "../../lib/types";
import { AssertionEditor, LEVEL_LABEL } from "../suites";

/**
 * The trace-to-test loop: a production answer that went wrong becomes a case, so the next version
 * is checked against it before it ships.
 */
export function TraceToCaseDialog({
  projectId,
  trace,
  onClose,
}: {
  projectId: string;
  trace: TraceDetail;
  onClose: () => void;
}) {
  const navigate = useNavigate();
  const [suiteId, setSuiteId] = useState("");
  const [key, setKey] = useState(() => `trace-${trace.traceId.slice(0, 8)}`);
  const [checks, setChecks] = useState<Assertion[]>([{ type: "llm_rubric", value: "" }]);
  const suites = useQuery({
    queryKey: ["suites", projectId, "editable"],
    queryFn: () => api.get<{ data: Suite[] }>(`/v1/projects/${projectId}/suites`, { limit: 200 }),
  });
  const editable = (suites.data?.data ?? []).filter((s) => s.level !== "platform");
  const matching = editable.filter((s) => s.level === "agent");
  const create = useMutation({
    mutationFn: () =>
      api.post<Case>(`/v1/projects/${projectId}/traces/${trace.traceId}/cases`, {
        suiteId,
        key,
        assert: checks,
      }),
    onSuccess: () => navigate({ to: `/p/${projectId}/suites/${suiteId}` }),
  });
  const err = create.error instanceof ApiError ? create.error : null;
  return (
    <Dialog
      open
      onClose={onClose}
      title="Add this trace to a suite"
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={!suiteId || !key || create.isPending}
            data-loading={create.isPending}
            onClick={() => create.mutate()}
          >
            Add case
          </button>
        </>
      }
    >
      <div className="form-grid">
        <p className="muted">
          The input of this trace becomes the case input
          {trace.output ? ", and its output is kept as the answer that went wrong" : ""}. Say what a
          good answer must do.
        </p>
        {create.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={create.error} />
        ) : null}
        <Field label="Suite" error={err?.fieldError("suiteId")}>
          {(p) => (
            <select
              {...p}
              className="select"
              value={suiteId}
              onChange={(e) => setSuiteId(e.target.value)}
            >
              <option value="">Choose a suite</option>
              {matching.length > 0 ? (
                <optgroup label="Agent suites">
                  {matching.map((s) => (
                    <option key={s.id} value={s.id}>
                      {s.name}
                    </option>
                  ))}
                </optgroup>
              ) : null}
              <optgroup label="Organisation suites">
                {editable
                  .filter((s) => s.level === "org")
                  .map((s) => (
                    <option key={s.id} value={s.id}>
                      {s.name} ({LEVEL_LABEL[s.level]})
                    </option>
                  ))}
              </optgroup>
            </select>
          )}
        </Field>
        <Field label="Case key" error={err?.fieldError("key")}>
          {(p) => (
            <input
              {...p}
              className="input data"
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
          )}
        </Field>
        <div className="field">
          <span className="field-label">Checks</span>
          <AssertionEditor value={checks} onChange={setChecks} />
        </div>
      </div>
    </Dialog>
  );
}

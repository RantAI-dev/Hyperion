import { useMutation, useQuery } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { ApiError, api } from "../../lib/api";
import type { Assertion, Case, CaseSpec, ChatMessage, Suite } from "../../lib/types";
import { AssertionEditor, assertionProblem, LEVEL_LABEL } from "../suites";
import { caseInputOf, caseKeyFrom } from "./request";

/** Keeps a playground exchange: the request becomes a case, optionally with this answer as expected. */
export function SaveCaseDialog({
  projectId,
  targetId,
  messages,
  vars,
  answer,
  onClose,
}: {
  projectId: string;
  targetId: string;
  messages: ChatMessage[];
  vars: Record<string, string>;
  answer: string;
  onClose: () => void;
}) {
  const navigate = useNavigate();
  const [suiteId, setSuiteId] = useState("");
  const [key, setKey] = useState(() => caseKeyFrom(messages));
  const [keepAnswer, setKeepAnswer] = useState(false);
  const [checks, setChecks] = useState<Assertion[]>([]);
  const suites = useQuery({
    queryKey: ["suites", projectId, "editable"],
    queryFn: () => api.get<{ data: Suite[] }>(`/v1/projects/${projectId}/suites`, { limit: 200 }),
  });
  const editable = (suites.data?.data ?? []).filter((s) => s.level !== "platform");
  // This agent's own suites first: that is where a case about its answer usually belongs.
  const ordered = [
    ...editable.filter((s) => s.targetId === targetId),
    ...editable.filter((s) => s.targetId !== targetId),
  ];
  const problem = checks.map(assertionProblem).find((p) => p !== null) ?? null;
  const save = useMutation({
    mutationFn: () => {
      const spec: CaseSpec = {
        key,
        input: caseInputOf(messages),
        ...(Object.keys(vars).length > 0 ? { vars } : {}),
        ...(keepAnswer ? { expected: answer } : {}),
        assert: checks,
      };
      return api.post<Case>(`/v1/projects/${projectId}/suites/${suiteId}/cases`, {
        spec,
        policy: "default",
      });
    },
    onSuccess: () => navigate({ to: `/p/${projectId}/suites/${suiteId}` }),
  });
  const err = save.error instanceof ApiError ? save.error : null;
  const isValid = suiteId !== "" && /^[a-z0-9]+(-[a-z0-9]+)*$/.test(key) && problem === null;

  return (
    <Dialog
      open
      onClose={onClose}
      title="Save as a test case"
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="save-case-form"
            className="btn btn-primary"
            disabled={!isValid || save.isPending}
            data-loading={save.isPending}
          >
            Save case
          </button>
        </>
      }
    >
      <form
        id="save-case-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          if (isValid) save.mutate();
        }}
      >
        {save.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={save.error} />
        ) : null}
        {suites.isError ? (
          <ErrorCallout error={suites.error} retry={() => suites.refetch()} />
        ) : null}
        <Field
          label="Suite"
          hint={
            suites.isSuccess && ordered.length === 0
              ? "No suite you can add to yet. Create one under Suites first."
              : undefined
          }
        >
          {(p) => (
            <select
              {...p}
              className="select"
              value={suiteId}
              disabled={suites.isPending}
              onChange={(e) => setSuiteId(e.target.value)}
            >
              <option value="">{suites.isPending ? "Loading suites…" : "Choose a suite"}</option>
              {ordered.map((s) => (
                <option key={s.id} value={s.id}>
                  {s.name} ({LEVEL_LABEL[s.level]})
                </option>
              ))}
            </select>
          )}
        </Field>
        <Field
          label="Case key"
          hint="Lower-case words joined by dashes. Runs match cases across versions by this key."
          error={err?.fieldError("spec/key") ?? err?.fieldError("key")}
        >
          {(p) => (
            <input
              {...p}
              className="input data"
              value={key}
              onChange={(e) => setKey(e.target.value)}
            />
          )}
        </Field>
        <label className="checkbox checkbox-block">
          <input
            type="checkbox"
            checked={keepAnswer}
            onChange={(e) => setKeepAnswer(e.target.checked)}
          />
          <span>
            <strong>Keep this answer as the expected answer</strong>
            <span className="muted">
              Similarity and faithfulness checks compare later answers against it.
            </span>
          </span>
        </label>
        <fieldset className="fieldset">
          <legend className="field-label">Checks</legend>
          <AssertionEditor
            value={checks}
            onChange={setChecks}
            emptyHint="No checks yet. Without one, the case only records what each version answers."
          />
          {problem ? <span className="field-hint">{problem}</span> : null}
        </fieldset>
      </form>
    </Dialog>
  );
}

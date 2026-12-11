import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { Assertion, Judge, OnlineEvaluator, OnlineEvaluatorFilter } from "../../lib/types";
import { AssertionEditor, assertionProblem, isJudged, SINGLE_ANSWER_GROUPS } from "../suites";
import { percentOf, rateOf, splitTags } from "./scorerFields";

export function EvaluatorDialog({
  projectId,
  existing,
  judges,
  onClose,
}: {
  projectId: string;
  existing: OnlineEvaluator | null;
  judges: Judge[];
  onClose: () => void;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/projects/${projectId}/online-evaluators`;
  const [name, setName] = useState(existing?.name ?? "");
  const [checks, setChecks] = useState<Assertion[]>(existing ? [existing.assertion] : []);
  const [percent, setPercent] = useState(existing ? percentOf(existing.sampleRate) : "10");
  const [targetKey, setTargetKey] = useState(existing?.filter.targetKey ?? "");
  const [environment, setEnvironment] = useState(existing?.filter.environment ?? "");
  const [tags, setTags] = useState((existing?.filter.tags ?? []).join(", "));
  const [judgeId, setJudgeId] = useState(existing?.judgeId ?? "");

  const check = checks[0];
  const judged = check ? isJudged(check.type) : false;
  const rate = rateOf(percent);
  const problem = check ? assertionProblem(check) : "Choose the check to run.";

  const body = () => {
    const filter: OnlineEvaluatorFilter = {};
    if (targetKey.trim()) filter.targetKey = targetKey.trim();
    if (environment.trim()) filter.environment = environment.trim();
    const tagList = splitTags(tags);
    if (tagList.length > 0) filter.tags = tagList;
    return {
      name: name.trim(),
      assertion: check,
      sampleRate: rate,
      filter,
      judgeId: judged && judgeId ? judgeId : null,
      isEnabled: existing?.isEnabled ?? true,
    };
  };
  const done = (text: string) => {
    client.invalidateQueries({ queryKey: ["online-evaluators", projectId] });
    toast(text);
    onClose();
  };
  const save = useMutation({
    mutationFn: () =>
      existing
        ? api.patch<OnlineEvaluator>(`${path}/${existing.id}`, body())
        : api.post<OnlineEvaluator>(path, body()),
    onSuccess: () => done(existing ? "Scorer saved" : "Scorer created"),
  });
  const remove = useMutation({
    mutationFn: () => api.del(`${path}/${existing?.id}`),
    onSuccess: () => done("Scorer deleted"),
  });
  const err = save.error instanceof ApiError ? save.error : null;
  const isValid = name.trim() !== "" && rate !== null && problem === null;

  return (
    <Dialog
      open
      onClose={onClose}
      title={existing ? existing.name : "New scorer"}
      footer={
        <>
          {existing ? (
            <button
              type="button"
              className="btn btn-ghost btn-danger"
              style={{ marginRight: "auto" }}
              disabled={remove.isPending}
              data-loading={remove.isPending}
              onClick={() => remove.mutate()}
            >
              Delete scorer
            </button>
          ) : null}
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="evaluator-form"
            className="btn btn-primary"
            disabled={!isValid || save.isPending}
            data-loading={save.isPending}
          >
            {existing ? "Save scorer" : "Create scorer"}
          </button>
        </>
      }
    >
      <form
        id="evaluator-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          if (isValid) save.mutate();
        }}
      >
        {save.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={save.error} />
        ) : null}
        {remove.error ? <ErrorCallout error={remove.error} /> : null}
        <Field label="Name" error={err?.fieldError("name")}>
          {(p) => (
            <input
              {...p}
              className="input"
              placeholder="Answers stay in Indonesian"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <fieldset className="fieldset">
          <legend className="field-label">Check</legend>
          <AssertionEditor
            value={checks}
            onChange={setChecks}
            limit={1}
            groups={SINGLE_ANSWER_GROUPS}
            emptyHint="A scorer runs exactly one check on each sampled trace's final answer."
          />
          {err?.fieldError("assertion") ? (
            <span className="field-error">{err.fieldError("assertion")}</span>
          ) : check && problem ? (
            <span className="field-hint">{problem}</span>
          ) : null}
        </fieldset>
        {judged ? (
          <Field
            label="Judge"
            hint="The model that scores this check. The default is the project judge marked default."
            error={err?.fieldError("judgeId")}
          >
            {(p) => (
              <select
                {...p}
                className="select"
                value={judgeId}
                onChange={(e) => setJudgeId(e.target.value)}
              >
                <option value="">Project default judge</option>
                {judges.map((j) => (
                  <option key={j.id} value={j.id}>
                    {j.name} ({j.model})
                  </option>
                ))}
              </select>
            )}
          </Field>
        ) : null}
        <Field
          label="Sample"
          hint={
            judged
              ? "Percent of matching traces to score. Each judged score is a model call you pay for."
              : "Percent of matching traces to score."
          }
          error={err?.fieldError("sampleRate") ?? (rate === null ? "Use 0 to 100." : undefined)}
        >
          {(p) => (
            <input
              {...p}
              className="input"
              inputMode="decimal"
              value={percent}
              onChange={(e) => setPercent(e.target.value)}
            />
          )}
        </Field>
        <fieldset className="fieldset">
          <legend className="field-label">Only traces that match</legend>
          <p className="field-hint">Leave all three empty to score every trace.</p>
          <div className="form-row">
            <Field label="Agent key" error={err?.fieldError("filter/targetKey")}>
              {(p) => (
                <input
                  {...p}
                  className="input data"
                  placeholder="support-bot"
                  value={targetKey}
                  onChange={(e) => setTargetKey(e.target.value)}
                />
              )}
            </Field>
            <Field label="Environment" error={err?.fieldError("filter/environment")}>
              {(p) => (
                <input
                  {...p}
                  className="input"
                  placeholder="production"
                  value={environment}
                  onChange={(e) => setEnvironment(e.target.value)}
                />
              )}
            </Field>
          </div>
          <Field
            label="Tags"
            hint="Comma separated. A trace needs every tag listed."
            error={err?.fieldError("filter/tags")}
          >
            {(p) => (
              <input
                {...p}
                className="input"
                placeholder="checkout, id-ID"
                value={tags}
                onChange={(e) => setTags(e.target.value)}
              />
            )}
          </Field>
        </fieldset>
      </form>
    </Dialog>
  );
}

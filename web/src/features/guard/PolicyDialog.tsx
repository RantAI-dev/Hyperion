import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { slug } from "../../lib/format";
import { PII_KINDS } from "../../lib/pii";
import type { Assertion, GuardPolicy } from "../../lib/types";
import { AssertionEditor, assertionProblem, type KindGroup } from "../suites";
import { STAGES } from "./policyText";

/** Checks that read only the text. Judged checks would call a model on the hot path; tool and
 * cost checks have nothing to read in a single message. */
const GUARD_GROUPS: readonly KindGroup[] = ["Safety", "Text", "Structure"];
const MAX_CHECKS = 20;

export function PolicyDialog({
  projectId,
  existing,
  onClose,
}: {
  projectId: string;
  existing: GuardPolicy | null;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/projects/${projectId}/guard-policies`;
  const [name, setName] = useState(existing?.name ?? "");
  const [key, setKey] = useState(existing?.key ?? "");
  const [keyTouched, setKeyTouched] = useState(existing !== null);
  const [stage, setStage] = useState<GuardPolicy["stage"]>(existing?.stage ?? "input");
  const [checks, setChecks] = useState<Assertion[]>(
    existing?.checks ?? [{ type: "prompt_injection" }],
  );
  const [redact, setRedact] = useState<string[]>(existing?.redactKinds ?? []);
  const [onFail, setOnFail] = useState<GuardPolicy["onFail"]>(existing?.onFail ?? "block");

  const problems = checks.map(assertionProblem);
  const firstProblem = problems.findIndex((p) => p !== null);
  const done = (text: string) => {
    client.invalidateQueries({ queryKey: ["guard-policies", projectId] });
    toast(text);
    onClose();
  };
  const body = () => ({
    name: name.trim(),
    // The key is what product code calls; it is fixed once created so a rename never breaks a caller.
    ...(existing ? {} : { key }),
    stage,
    checks,
    redactKinds: redact,
    onFail,
  });
  const save = useMutation({
    mutationFn: () =>
      existing
        ? api.patch<GuardPolicy>(`${path}/${existing.id}`, body())
        : api.post<GuardPolicy>(path, { ...body(), isEnabled: true }),
    onSuccess: () => done(existing ? "Policy saved" : "Policy created"),
  });
  const remove = useMutation({
    mutationFn: () => api.del(`${path}/${existing?.id}`),
    onSuccess: () => done("Policy deleted"),
  });
  const err = save.error instanceof ApiError ? save.error : null;
  const keyError =
    err?.fieldError("key") ??
    (err?.is("conflict") ? "Another policy in this project already uses this key." : undefined);
  const fieldErrors = err?.fieldErrors ?? [];
  const checkErrors = fieldErrors.filter((e) => /^\/?checks\b/.test(e.field));
  const redactError = fieldErrors.find((e) => /^\/?redactKinds\b/.test(e.field))?.message;
  // A field this form shows inline is handled; anything else falls back to the callout.
  const inline = /^\/?(key|name|checks|redactKinds)\b/;
  const handled =
    keyError !== undefined ||
    (fieldErrors.length > 0 && fieldErrors.every((e) => inline.test(e.field)));
  const isValid = name.trim() !== "" && key !== "" && checks.length > 0 && firstProblem === -1;

  return (
    <Dialog
      open
      onClose={onClose}
      size="wide"
      title={existing ? existing.name : "New guard policy"}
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
              Delete policy
            </button>
          ) : null}
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="guard-policy-form"
            className="btn btn-primary"
            disabled={!isValid || save.isPending}
            data-loading={save.isPending}
          >
            {existing ? "Save policy" : "Create policy"}
          </button>
        </>
      }
    >
      <form
        id="guard-policy-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          if (isValid) save.mutate();
        }}
      >
        {save.error && !handled ? <ErrorCallout error={save.error} /> : null}
        {remove.error ? <ErrorCallout error={remove.error} /> : null}
        <div className="form-row">
          <Field label="Name" error={err?.fieldError("name")}>
            {(p) => (
              <input
                {...p}
                className="input"
                placeholder="Support chat input"
                value={name}
                onChange={(e) => {
                  setName(e.target.value);
                  if (!keyTouched) setKey(slug(e.target.value));
                }}
              />
            )}
          </Field>
          <Field
            label="Key"
            hint={
              existing
                ? "Your code calls this key, so it cannot change."
                : "Your code calls the policy by this key."
            }
            error={keyError}
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                placeholder="support-input"
                value={key}
                readOnly={existing !== null}
                onChange={(e) => {
                  setKeyTouched(true);
                  setKey(slug(e.target.value));
                }}
              />
            )}
          </Field>
        </div>
        <fieldset className="choice">
          <legend className="field-label">Runs on</legend>
          {STAGES.map(([id, title, detail]) => (
            <label key={id} className="choice-option" data-checked={stage === id}>
              <input
                type="radio"
                name="guard-stage"
                checked={stage === id}
                onChange={() => setStage(id)}
              />
              <span>
                <strong>{title}</strong>
                <span className="muted">{detail}</span>
              </span>
            </label>
          ))}
        </fieldset>
        <fieldset className="fieldset">
          <legend className="field-label">Run these checks</legend>
          <AssertionEditor
            value={checks}
            onChange={setChecks}
            limit={MAX_CHECKS}
            groups={GUARD_GROUPS}
            emptyHint="Add at least one check. Only checks that need no model call are offered, so a decision takes a millisecond or less."
          />
          {checkErrors.length > 0 ? (
            <ul className="field-error-list">
              {checkErrors.map((e) => (
                <li key={e.field} className="field-error">
                  {checkLabel(e.field)}
                  {e.message}
                </li>
              ))}
            </ul>
          ) : firstProblem !== -1 ? (
            <span className="field-hint">
              Check {firstProblem + 1}: {problems[firstProblem]}
            </span>
          ) : null}
        </fieldset>
        <fieldset className="fieldset">
          <legend className="field-label">Redact from the text</legend>
          <p className="field-hint">
            Your product gets the text back with each match replaced by a placeholder such as
            [REDACTED:email], whatever the decision.
          </p>
          {PII_KINDS.map(([id, label]) => (
            <label key={id} className="checkbox">
              <input
                type="checkbox"
                checked={redact.includes(id)}
                onChange={(e) =>
                  setRedact((k) => (e.target.checked ? [...k, id] : k.filter((x) => x !== id)))
                }
              />
              {label}
            </label>
          ))}
          {redactError ? <span className="field-error">{redactError}</span> : null}
        </fieldset>
        <fieldset className="choice">
          <legend className="field-label">When a check fails</legend>
          <label className="choice-option" data-checked={onFail === "block"}>
            <input
              type="radio"
              name="guard-on-fail"
              checked={onFail === "block"}
              onChange={() => setOnFail("block")}
            />
            <span>
              <strong>Block</strong>
              <span className="muted">
                The decision is block. Your product should stop the text and answer with its own
                refusal.
              </span>
            </span>
          </label>
          <label className="choice-option" data-checked={onFail === "flag"}>
            <input
              type="radio"
              name="guard-on-fail"
              checked={onFail === "flag"}
              onChange={() => setOnFail("flag")}
            />
            <span>
              <strong>Flag</strong>
              <span className="muted">
                The decision is flag. The text goes through and you log or review it. A safe way to
                try a new policy on real traffic.
              </span>
            </span>
          </label>
        </fieldset>
      </form>
    </Dialog>
  );
}

/** "checks/2" or "/checks/2/value" → "Check 3: ", numbered as a person sees the rows. */
function checkLabel(field: string): string {
  const index = /checks\/(\d+)/.exec(field)?.[1];
  return index === undefined ? "" : `Check ${Number(index) + 1}: `;
}

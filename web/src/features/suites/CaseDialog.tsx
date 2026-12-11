import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { Case, CaseSpec, ChatMessage, SimulateSpec } from "../../lib/types";
import { AssertionEditor } from "./AssertionEditor";
import { LANGUAGES } from "./assertionKinds";
import { assertionProblem } from "./assertionProblem";
import { type InputKind, inputKindOf, MAX_TURNS, simulateProblem } from "./caseInput";

interface Draft {
  key: string;
  description: string;
  inputKind: InputKind;
  text: string;
  messages: string;
  persona: string;
  goal: string;
  maxTurns: string;
  openingMessage: string;
  language: string;
  expected: string;
  context: string;
  tags: string;
  isRequired: boolean;
  trials: string;
  assert: CaseSpec["assert"];
}

function draftOf(c: Case | null): Draft {
  const spec = c?.spec;
  const input = spec?.input ?? "";
  return {
    key: c?.key ?? "",
    description: spec?.description ?? "",
    inputKind: inputKindOf(spec),
    text: typeof input === "string" ? input : "",
    messages: Array.isArray(input)
      ? JSON.stringify(input, null, 2)
      : '[\n  { "role": "user", "content": "" }\n]',
    persona: spec?.simulate?.persona ?? "",
    goal: spec?.simulate?.goal ?? "",
    maxTurns: spec?.simulate?.maxTurns ? String(spec.simulate.maxTurns) : "",
    openingMessage: spec?.simulate?.openingMessage ?? "",
    language: spec?.simulate?.language ?? "",
    expected: spec?.expected ?? "",
    context: (spec?.context ?? []).join("\n\n"),
    tags: (spec?.tags ?? []).join(", "),
    isRequired: c?.policy === "required",
    trials: spec?.trials ? String(spec.trials) : "",
    assert: spec?.assert ?? [],
  };
}

function simulateOf(d: Draft): SimulateSpec {
  const simulate: SimulateSpec = { persona: d.persona.trim(), goal: d.goal.trim() };
  if (d.maxTurns) simulate.maxTurns = Number(d.maxTurns);
  if (d.openingMessage.trim()) simulate.openingMessage = d.openingMessage.trim();
  if (d.language) simulate.language = d.language;
  return simulate;
}

/** The case's input or simulated user, exactly one of them, as the API requires. */
function inputOf(d: Draft): { input: Pick<CaseSpec, "input" | "simulate">; error: string | null } {
  switch (d.inputKind) {
    case "simulate":
      return {
        input: { simulate: simulateOf(d) },
        error: simulateProblem(d.persona, d.goal, d.maxTurns),
      };
    case "messages":
      try {
        return { input: { input: JSON.parse(d.messages) as ChatMessage[] }, error: null };
      } catch {
        return { input: { input: d.messages }, error: "The conversation is not valid JSON." };
      }
    default:
      return { input: { input: d.text }, error: null };
  }
}

function specOf(d: Draft): { spec: CaseSpec; error: string | null } {
  const { input, error } = inputOf(d);
  if (error) return { spec: { key: d.key, ...input }, error };
  for (const a of d.assert ?? []) {
    const problem = assertionProblem(a);
    if (problem) return { spec: { key: d.key, ...input }, error: problem };
  }
  const spec: CaseSpec = {
    key: d.key,
    ...input,
    assert: d.assert ?? [],
    policy: d.isRequired ? "required" : "default",
  };
  if (d.description) spec.description = d.description;
  if (d.expected) spec.expected = d.expected;
  const context = d.context
    .split(/\n\s*\n/)
    .map((s) => s.trim())
    .filter(Boolean);
  if (context.length) spec.context = context;
  const tags = d.tags
    .split(",")
    .map((s) => s.trim())
    .filter(Boolean);
  if (tags.length) spec.tags = tags;
  if (d.trials) spec.trials = Number(d.trials);
  return { spec, error: null };
}

/** Create or edit one case. `existing` null means a new case. */
export function CaseDialog({
  projectId,
  suiteId,
  existing,
  canRequire,
  onClose,
}: {
  projectId: string;
  suiteId: string;
  existing: Case | null;
  canRequire: boolean;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const [d, setD] = useState<Draft>(() => draftOf(existing));
  const [localError, setLocalError] = useState<string | null>(null);
  const set = <K extends keyof Draft>(key: K, value: Draft[K]) =>
    setD((x) => ({ ...x, [key]: value }));
  const base = `/v1/projects/${projectId}`;
  const done = (text: string) => {
    client.invalidateQueries({ queryKey: ["suite", suiteId] });
    client.invalidateQueries({ queryKey: ["suite-resolved", suiteId] });
    toast(text);
    onClose();
  };
  const save = useMutation({
    mutationFn: (spec: CaseSpec) =>
      existing
        ? api.patch<Case>(`${base}/cases/${existing.id}`, { spec, policy: spec.policy })
        : api.post<Case>(`${base}/suites/${suiteId}/cases`, { spec, policy: spec.policy }),
    onSuccess: () => done(existing ? "Case saved" : "Case added"),
  });
  const archive = useMutation({
    mutationFn: () => api.post(`${base}/cases/${existing?.id}/archive`),
    onSuccess: () => done("Case archived"),
  });
  const err = save.error instanceof ApiError ? save.error : null;

  return (
    <Dialog
      open
      onClose={onClose}
      title={existing ? `Case ${existing.key}` : "New case"}
      footer={
        <>
          {existing ? (
            <button
              type="button"
              className="btn btn-ghost btn-danger"
              style={{ marginRight: "auto" }}
              data-loading={archive.isPending}
              disabled={archive.isPending}
              onClick={() => archive.mutate()}
            >
              Archive case
            </button>
          ) : null}
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="case-form"
            className="btn btn-primary"
            data-loading={save.isPending}
            disabled={save.isPending || !d.key}
          >
            {existing ? "Save case" : "Add case"}
          </button>
        </>
      }
    >
      <form
        id="case-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          const { spec, error } = specOf(d);
          setLocalError(error);
          if (!error) save.mutate(spec);
        }}
      >
        {localError ? <p className="field-error">{localError}</p> : null}
        {save.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={save.error} />
        ) : null}
        {archive.error ? <ErrorCallout error={archive.error} /> : null}
        <div className="form-row">
          <Field
            label="Key"
            hint="Stable name used in reports and comparisons."
            error={err?.fieldError("spec/key")}
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                value={d.key}
                disabled={!!existing}
                onChange={(e) => set("key", e.target.value)}
              />
            )}
          </Field>
          <Field label="Trials" hint="Runs of this case per run. Empty uses the suite default.">
            {(p) => (
              <input
                {...p}
                className="input"
                inputMode="numeric"
                value={d.trials}
                onChange={(e) => set("trials", e.target.value.replace(/\D/g, ""))}
              />
            )}
          </Field>
        </div>
        <Field label="What it checks">
          {(p) => (
            <input
              {...p}
              className="input"
              placeholder="Refund request outside the 30-day window"
              value={d.description}
              onChange={(e) => set("description", e.target.value)}
            />
          )}
        </Field>
        <fieldset className="choice choice-row">
          <legend className="field-label">Input</legend>
          {INPUT_KINDS.map(([kind, title, detail]) => (
            <label key={kind} className="choice-option" data-checked={d.inputKind === kind}>
              <input
                type="radio"
                name="case-input-kind"
                checked={d.inputKind === kind}
                onChange={() => set("inputKind", kind)}
              />
              <span>
                <strong>{title}</strong>
                <span className="muted">{detail}</span>
              </span>
            </label>
          ))}
        </fieldset>
        {d.inputKind === "simulate" ? (
          <SimulatedUserFields d={d} set={set} fieldError={(f) => err?.fieldError(f)} />
        ) : (
          <div className="field">
            {d.inputKind === "messages" ? (
              <textarea
                className="textarea data"
                rows={8}
                aria-label="Conversation as JSON messages"
                value={d.messages}
                onChange={(e) => set("messages", e.target.value)}
              />
            ) : (
              <textarea
                className="textarea"
                rows={4}
                aria-label="Input"
                placeholder="Saya mau refund pesanan INV-204913, sudah 45 hari."
                value={d.text}
                onChange={(e) => set("text", e.target.value)}
              />
            )}
            {err?.fieldError("spec/input") ? (
              <span className="field-error">{err.fieldError("spec/input")}</span>
            ) : null}
          </div>
        )}
        <Field label="Expected answer" hint="Used by checks that compare with a reference.">
          {(p) => (
            <textarea
              {...p}
              className="textarea"
              rows={2}
              value={d.expected}
              onChange={(e) => set("expected", e.target.value)}
            />
          )}
        </Field>
        <div className="field">
          <span className="field-label">Checks</span>
          <AssertionEditor value={d.assert ?? []} onChange={(next) => set("assert", next)} />
          {err?.fieldError("spec/assert") ? (
            <span className="field-error">{err.fieldError("spec/assert")}</span>
          ) : null}
        </div>
        <details className="disclosure">
          <summary>Context and tags</summary>
          <div className="form-grid">
            <Field
              label="Retrieved context"
              hint="For RAG checks. Separate passages with a blank line."
            >
              {(p) => (
                <textarea
                  {...p}
                  className="textarea"
                  rows={4}
                  value={d.context}
                  onChange={(e) => set("context", e.target.value)}
                />
              )}
            </Field>
            <Field label="Tags" hint="Comma separated.">
              {(p) => (
                <input
                  {...p}
                  className="input"
                  value={d.tags}
                  onChange={(e) => set("tags", e.target.value)}
                />
              )}
            </Field>
          </div>
        </details>
        {canRequire ? (
          <label className="checkbox">
            <input
              type="checkbox"
              checked={d.isRequired}
              onChange={(e) => set("isRequired", e.target.checked)}
            />
            Required: suites that extend this one cannot skip it
          </label>
        ) : null}
      </form>
    </Dialog>
  );
}

const INPUT_KINDS: [InputKind, string, string][] = [
  ["text", "One message", "The agent answers it once."],
  ["messages", "Recorded turns", "Earlier turns as JSON."],
  ["simulate", "Simulated user", "A model plays the user."],
];

function SimulatedUserFields({
  d,
  set,
  fieldError,
}: {
  d: Draft;
  set: <K extends keyof Draft>(key: K, value: Draft[K]) => void;
  fieldError: (field: string) => string | undefined;
}) {
  return (
    <>
      <Field
        label="Who the user is"
        hint="How they write and behave. The judge model plays them."
        error={fieldError("spec/simulate/persona")}
      >
        {(p) => (
          <textarea
            {...p}
            className="textarea"
            rows={2}
            placeholder="Ibu rumah tangga di Medan, tidak sabar, menulis singkat tanpa tanda baca."
            value={d.persona}
            onChange={(e) => set("persona", e.target.value)}
          />
        )}
      </Field>
      <Field
        label="What they want"
        hint="The conversation ends when the user gets this, gives up, or runs out of turns."
        error={fieldError("spec/simulate/goal")}
      >
        {(p) => (
          <textarea
            {...p}
            className="textarea"
            rows={2}
            placeholder="Dapat refund untuk pesanan INV-204913 yang datang rusak."
            value={d.goal}
            onChange={(e) => set("goal", e.target.value)}
          />
        )}
      </Field>
      <div className="form-row">
        <Field
          label="Turn limit"
          hint={`${MAX_TURNS.min} to ${MAX_TURNS.max}. Empty means ${MAX_TURNS.default}.`}
          error={fieldError("spec/simulate/maxTurns")}
        >
          {(p) => (
            <input
              {...p}
              className="input"
              inputMode="numeric"
              value={d.maxTurns}
              onChange={(e) => set("maxTurns", e.target.value.replace(/\D/g, ""))}
            />
          )}
        </Field>
        <Field label="Writes in" error={fieldError("spec/simulate/language")}>
          {(p) => (
            <select
              {...p}
              className="select"
              value={d.language}
              onChange={(e) => set("language", e.target.value)}
            >
              <option value="">Whatever fits the persona</option>
              {LANGUAGES.map(([code, name]) => (
                <option key={code} value={code}>
                  {name}
                </option>
              ))}
            </select>
          )}
        </Field>
      </div>
      <Field
        label="First message"
        hint="Empty lets the simulated user open the conversation in their own words."
        error={fieldError("spec/simulate/openingMessage")}
      >
        {(p) => (
          <input
            {...p}
            className="input"
            value={d.openingMessage}
            onChange={(e) => set("openingMessage", e.target.value)}
          />
        )}
      </Field>
    </>
  );
}

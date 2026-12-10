import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { GateSpec, Suite } from "../../lib/types";

const TRIGGERS = [
  ["publish", "Every published version"],
  ["prompt_change", "Prompt changes"],
  ["model_change", "Model changes"],
  ["knowledge_update", "Knowledge base updates"],
  ["schedule", "Nightly"],
] as const;

const num = (s: string) => (s.trim() === "" ? null : Number(s));
const str = (n: number | null | undefined) => (n === null || n === undefined ? "" : String(n));

export function SuiteSettings({ projectId, suite }: { projectId: string; suite: Suite }) {
  const client = useQueryClient();
  const toast = useToast();
  const navigate = useNavigate();
  const [name, setName] = useState(suite.name);
  const [description, setDescription] = useState(suite.description);
  const [triggers, setTriggers] = useState<string[]>(suite.triggers);
  const [gate, setGate] = useState({
    minPassRate: str(suite.gate.minPassRate),
    maxRegressions: str(suite.gate.maxRegressions),
    maxCostUsd: suite.gate.maxCostMicroUsd ? String(suite.gate.maxCostMicroUsd / 1_000_000) : "",
    maxLatencyP95Ms: str(suite.gate.maxLatencyP95Ms),
    requireRequiredCases: suite.gate.requireRequiredCases ?? true,
  });
  const path = `/v1/projects/${projectId}/suites/${suite.id}`;
  const save = useMutation({
    mutationFn: () => {
      const g: GateSpec = {
        minPassRate: num(gate.minPassRate),
        maxRegressions: num(gate.maxRegressions),
        maxCostMicroUsd: gate.maxCostUsd ? Math.round(Number(gate.maxCostUsd) * 1_000_000) : null,
        maxLatencyP95Ms: num(gate.maxLatencyP95Ms),
        requireRequiredCases: gate.requireRequiredCases,
      };
      return api.patch<Suite>(path, { name, description, triggers, gate: g });
    },
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["suite", suite.id] });
      client.invalidateQueries({ queryKey: ["suites", projectId] });
      toast("Suite saved");
    },
  });
  const archive = useMutation({
    mutationFn: () => api.post(`${path}/archive`),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["suites", projectId] });
      toast("Suite archived");
      navigate({ to: `/p/${projectId}/suites` });
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;
  return (
    <>
      <form
        className="form-grid form-narrow"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        {save.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={save.error} />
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
          <legend className="field-label">Run automatically on</legend>
          {TRIGGERS.map(([id, label]) => (
            <label key={id} className="checkbox">
              <input
                type="checkbox"
                checked={triggers.includes(id)}
                onChange={(e) =>
                  setTriggers((t) => (e.target.checked ? [...t, id] : t.filter((x) => x !== id)))
                }
              />
              {label}
            </label>
          ))}
        </fieldset>
        <fieldset className="fieldset">
          <legend className="field-label">Gate</legend>
          <p className="field-hint">
            A run that misses any of these fails the gate, and CI blocks the merge.
          </p>
          <div className="form-row">
            <Field
              label="Minimum pass rate"
              hint="0 to 1, for example 0.9."
              error={err?.fieldError("gate/minPassRate")}
            >
              {(p) => (
                <input
                  {...p}
                  className="input"
                  inputMode="decimal"
                  value={gate.minPassRate}
                  onChange={(e) => setGate((g) => ({ ...g, minPassRate: e.target.value }))}
                />
              )}
            </Field>
            <Field label="Most regressed cases" hint="Against the previous version.">
              {(p) => (
                <input
                  {...p}
                  className="input"
                  inputMode="numeric"
                  value={gate.maxRegressions}
                  onChange={(e) => setGate((g) => ({ ...g, maxRegressions: e.target.value }))}
                />
              )}
            </Field>
          </div>
          <div className="form-row">
            <Field label="Most cost per run (USD)">
              {(p) => (
                <input
                  {...p}
                  className="input"
                  inputMode="decimal"
                  value={gate.maxCostUsd}
                  onChange={(e) => setGate((g) => ({ ...g, maxCostUsd: e.target.value }))}
                />
              )}
            </Field>
            <Field label="Slowest p95 (ms)">
              {(p) => (
                <input
                  {...p}
                  className="input"
                  inputMode="numeric"
                  value={gate.maxLatencyP95Ms}
                  onChange={(e) => setGate((g) => ({ ...g, maxLatencyP95Ms: e.target.value }))}
                />
              )}
            </Field>
          </div>
          <label className="checkbox">
            <input
              type="checkbox"
              checked={gate.requireRequiredCases}
              onChange={(e) => setGate((g) => ({ ...g, requireRequiredCases: e.target.checked }))}
            />
            Fail when any required case fails, whatever the pass rate
          </label>
        </fieldset>
        <div className="form-actions">
          <button
            type="submit"
            className="btn btn-primary"
            data-loading={save.isPending}
            disabled={save.isPending || !name}
          >
            Save suite
          </button>
        </div>
      </form>
      <Section
        title="Archive"
        description="An archived suite stops running and leaves every list. Its runs stay readable."
      >
        {archive.error ? <ErrorCallout error={archive.error} /> : null}
        <div>
          <button
            type="button"
            className="btn btn-danger"
            data-loading={archive.isPending}
            disabled={archive.isPending}
            onClick={() => archive.mutate()}
          >
            Archive suite
          </button>
        </div>
      </Section>
    </>
  );
}

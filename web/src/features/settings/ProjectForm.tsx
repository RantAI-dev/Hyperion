import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { Project } from "../../lib/types";

const REDACTION: [string, string][] = [
  ["email", "Email addresses"],
  ["phone", "Phone numbers, including +62 and 08…"],
  ["card", "Payment card numbers"],
  ["nik", "Indonesian NIK"],
  ["iban", "IBAN"],
];

export function ProjectForm({ project }: { project: Project }) {
  const client = useQueryClient();
  const toast = useToast();
  const s = project.settings;
  const [name, setName] = useState(project.name);
  const [retention, setRetention] = useState(s.retentionDays ? String(s.retentionDays) : "");
  const [kinds, setKinds] = useState<string[]>(s.redaction?.kinds ?? []);
  const [budget, setBudget] = useState(
    s.budgetMicroUsdPerMonth ? String(s.budgetMicroUsdPerMonth / 1_000_000) : "",
  );
  const save = useMutation({
    mutationFn: () =>
      api.patch<Project>(`/v1/projects/${project.id}`, {
        name,
        settings: {
          retentionDays: retention ? Number(retention) : null,
          redaction: { kinds },
          budgetMicroUsdPerMonth: budget ? Math.round(Number(budget) * 1_000_000) : null,
        },
      }),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["project", project.id] });
      client.invalidateQueries({ queryKey: ["org-projects", project.orgId] });
      toast("Project saved");
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;
  return (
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
      <Field label="Project name" error={err?.fieldError("name")}>
        {(p) => (
          <input {...p} className="input" value={name} onChange={(e) => setName(e.target.value)} />
        )}
      </Field>
      <div className="form-row">
        <Field
          label="Keep traces for (days)"
          hint="Empty keeps them until you delete them."
          error={err?.fieldError("settings/retentionDays")}
        >
          {(p) => (
            <input
              {...p}
              className="input"
              inputMode="numeric"
              value={retention}
              onChange={(e) => setRetention(e.target.value.replace(/\D/g, ""))}
            />
          )}
        </Field>
        <Field
          label="Monthly model budget (USD)"
          hint="Runs stop queuing once this month's spend reaches it."
        >
          {(p) => (
            <input
              {...p}
              className="input"
              inputMode="decimal"
              placeholder="No limit"
              value={budget}
              onChange={(e) => setBudget(e.target.value)}
            />
          )}
        </Field>
      </div>
      <fieldset className="fieldset">
        <legend className="field-label">Redact before storing</legend>
        <p className="field-hint">
          Matching text in incoming traces is replaced with a placeholder before it is written. This
          cannot be undone for traces already stored.
        </p>
        {REDACTION.map(([id, label]) => (
          <label key={id} className="checkbox">
            <input
              type="checkbox"
              checked={kinds.includes(id)}
              onChange={(e) =>
                setKinds((k) => (e.target.checked ? [...k, id] : k.filter((x) => x !== id)))
              }
            />
            {label}
          </label>
        ))}
      </fieldset>
      <div className="form-actions">
        <button
          type="submit"
          className="btn btn-primary"
          data-loading={save.isPending}
          disabled={save.isPending || !name.trim()}
        >
          Save project
        </button>
      </div>
    </form>
  );
}

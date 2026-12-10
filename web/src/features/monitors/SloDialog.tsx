import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { Slo, Target } from "../../lib/types";
import { INDICATORS, indicatorOf } from "./indicators";

const WINDOWS: [number, string][] = [
  [15, "15 minutes"],
  [60, "1 hour"],
  [360, "6 hours"],
  [1440, "1 day"],
  [10080, "7 days"],
];

export function SloDialog({
  projectId,
  existing,
  onClose,
}: {
  projectId: string;
  existing: Slo | null;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/projects/${projectId}/slos`;
  const [name, setName] = useState(existing?.name ?? "");
  const [indicator, setIndicator] = useState(existing?.indicator ?? "latency_p95_ms");
  const [objective, setObjective] = useState(existing ? String(existing.objective) : "");
  const [windowMinutes, setWindowMinutes] = useState(existing?.windowMinutes ?? 60);
  const [targetId, setTargetId] = useState(existing?.targetId ?? "");
  const ind = indicatorOf(indicator);
  const targets = useQuery({
    queryKey: ["targets-all", projectId],
    queryFn: () => api.get<{ data: Target[] }>(`/v1/projects/${projectId}/targets`, { limit: 200 }),
  });
  const body = () => ({
    name,
    indicator,
    comparator: ind.comparator,
    objective: Number(objective),
    windowMinutes,
    targetId: targetId || null,
    isEnabled: existing?.isEnabled ?? true,
  });
  const done = (text: string) => {
    client.invalidateQueries({ queryKey: ["slos", projectId] });
    toast(text);
    onClose();
  };
  const save = useMutation({
    mutationFn: () =>
      existing ? api.patch<Slo>(`${path}/${existing.id}`, body()) : api.post<Slo>(path, body()),
    onSuccess: () => done(existing ? "Objective saved" : "Objective created"),
  });
  const remove = useMutation({
    mutationFn: () => api.del(`${path}/${existing?.id}`),
    onSuccess: () => done("Objective deleted"),
  });
  const err = save.error instanceof ApiError ? save.error : null;
  const isValid = name.trim() && objective.trim() !== "" && !Number.isNaN(Number(objective));
  return (
    <Dialog
      open
      onClose={onClose}
      title={existing ? existing.name : "New objective"}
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
              Delete objective
            </button>
          ) : null}
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="slo-form"
            className="btn btn-primary"
            disabled={!isValid || save.isPending}
            data-loading={save.isPending}
          >
            {existing ? "Save objective" : "Create objective"}
          </button>
        </>
      }
    >
      <form
        id="slo-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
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
              placeholder="Support bot answers fast"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <div className="form-row">
          <Field label="Measure" error={err?.fieldError("indicator")}>
            {(p) => (
              <select
                {...p}
                className="select"
                value={indicator}
                onChange={(e) => setIndicator(e.target.value)}
              >
                {INDICATORS.map((i) => (
                  <option key={i.id} value={i.id}>
                    {i.label}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field
            label={ind.comparator === "lte" ? "Must stay at or below" : "Must stay at or above"}
            hint={ind.unit}
            error={err?.fieldError("objective")}
          >
            {(p) => (
              <input
                {...p}
                className="input"
                inputMode="decimal"
                placeholder={ind.placeholder}
                value={objective}
                onChange={(e) => setObjective(e.target.value)}
              />
            )}
          </Field>
        </div>
        <div className="form-row">
          <Field label="Over the last">
            {(p) => (
              <select
                {...p}
                className="select"
                value={windowMinutes}
                onChange={(e) => setWindowMinutes(Number(e.target.value))}
              >
                {WINDOWS.map(([m, label]) => (
                  <option key={m} value={m}>
                    {label}
                  </option>
                ))}
              </select>
            )}
          </Field>
          <Field label="For">
            {(p) => (
              <select
                {...p}
                className="select"
                value={targetId}
                onChange={(e) => setTargetId(e.target.value)}
              >
                <option value="">Every agent</option>
                {(targets.data?.data ?? []).map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
        </div>
      </form>
    </Dialog>
  );
}

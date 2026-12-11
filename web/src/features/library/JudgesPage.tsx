import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Dialog } from "../../components/Dialog";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { Mark } from "../../components/Mark";
import { PageHead } from "../../components/Page";
import { Tabs } from "../../components/Tabs";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { ago, pct, slug } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { Judge } from "../../lib/types";
import { JudgeTemplates } from "./JudgeTemplates";
import { agreementTone } from "./templates";

const TABS = [
  ["judges", "Your judges"],
  ["templates", "Ready-made judges"],
] as const;
type Tab = (typeof TABS)[number][0];

export function JudgesPage() {
  const projectId = useProjectId();
  // The tab lives in the URL so a link (or the back button) lands on the same tab.
  const search = useSearch({ strict: false }) as { tab?: string };
  const navigate = useNavigate();
  const tab: Tab = TABS.find(([id]) => id === search.tab)?.[0] ?? "judges";
  const setTab = (next: Tab) =>
    navigate({ to: ".", search: next === "judges" ? {} : { tab: next }, replace: true });
  const client = useQueryClient();
  const toast = useToast();
  const [editing, setEditing] = useState<Judge | "new" | null>(null);
  useTopbar([{ label: "Judges" }]);
  const path = `/v1/projects/${projectId}/judges`;
  const judges = useQuery({
    queryKey: ["judges", projectId],
    queryFn: () => api.get<{ data: Judge[] }>(path),
  });
  const calibrate = useMutation({
    mutationFn: (id: string) => api.post(`${path}/${id}/calibrate`),
    onSuccess: () => {
      toast("Calibration started. Agreement updates when it finishes.");
      client.invalidateQueries({ queryKey: ["judges", projectId] });
    },
  });
  const newButton = (
    <button type="button" className="btn btn-primary" onClick={() => setEditing("new")}>
      New judge
    </button>
  );
  return (
    <>
      <PageHead
        title="Judges"
        description="The models that score rubric, faithfulness and other judged checks. Calibrate a judge against answers people labelled in Review before you trust it to block a release."
        actions={newButton}
      />
      <Tabs label="Judges" tabs={TABS} value={tab} onChange={setTab} />
      {tab === "templates" ? (
        judges.isPending ? (
          <SkeletonRows rows={8} />
        ) : judges.isError ? (
          <ErrorCallout error={judges.error} retry={() => judges.refetch()} />
        ) : (
          <JudgeTemplates projectId={projectId} judges={judges.data.data} />
        )
      ) : judges.isPending ? (
        <SkeletonRows rows={4} />
      ) : judges.isError ? (
        <ErrorCallout error={judges.error} retry={() => judges.refetch()} />
      ) : judges.data.data.length === 0 ? (
        <Empty title="No judges yet" action={newButton}>
          Judged checks need one. Add the model API key under{" "}
          <Link to={`/p/${projectId}/settings`}>Settings, Secrets</Link> first.
        </Empty>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Judge</th>
                <th>Model</th>
                <th className="num">Agreement</th>
                <th className="num">Kappa</th>
                <th>Calibrated</th>
                <th>
                  <span className="visually-hidden">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {judges.data.data.map((j) => (
                <tr key={j.id}>
                  <td>
                    <button type="button" className="row-link" onClick={() => setEditing(j)}>
                      {j.name}
                    </button>
                    {j.isDefault ? <span className="faint"> (default)</span> : null}
                  </td>
                  <td className="data">
                    {j.provider}/{j.model}
                  </td>
                  <td className="num">{j.agreement ? pct(j.agreement.accuracy) : "–"}</td>
                  <td className="num">
                    {j.agreement ? (
                      <Mark tone={agreementTone(j.agreement.cohenKappa)}>
                        {j.agreement.cohenKappa === null
                          ? "n/a"
                          : j.agreement.cohenKappa.toFixed(2)}
                      </Mark>
                    ) : (
                      "–"
                    )}
                  </td>
                  <td className="faint">
                    {j.agreement
                      ? `${ago(j.agreement.computedAt)}, ${j.agreement.n} items`
                      : "Never"}
                  </td>
                  <td className="num">
                    <button
                      type="button"
                      className="btn btn-sm btn-ghost"
                      disabled={calibrate.isPending}
                      onClick={() => calibrate.mutate(j.id)}
                    >
                      Calibrate
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {calibrate.error ? <ErrorCallout error={calibrate.error} /> : null}
      {editing ? (
        <JudgeDialog
          projectId={projectId}
          existing={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
        />
      ) : null}
    </>
  );
}

const MODELS: Record<Judge["provider"], string> = {
  openai: "gpt-5-mini",
  anthropic: "claude-haiku-5-5",
};

function JudgeDialog({
  projectId,
  existing,
  onClose,
}: {
  projectId: string;
  existing: Judge | null;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const cfg = existing?.config ?? {};
  const [name, setName] = useState(existing?.name ?? "");
  const [provider, setProvider] = useState<Judge["provider"]>(existing?.provider ?? "openai");
  const [model, setModel] = useState(existing?.model ?? MODELS.openai);
  const [secret, setSecret] = useState(cfg.apiKeySecret ?? "OPENAI_API_KEY");
  const [baseUrl, setBaseUrl] = useState(cfg.baseUrl ?? "");
  // Empty sends no setting, and the worker then judges at 0.
  const [temperature, setTemperature] = useState(
    cfg.temperature === undefined ? "" : String(cfg.temperature),
  );
  const [isDefault, setDefault] = useState(existing?.isDefault ?? true);
  const key = slug(existing?.key ?? name);
  const path = `/v1/projects/${projectId}/judges`;
  const save = useMutation({
    mutationFn: () => {
      const body = {
        key,
        name,
        provider,
        model,
        isDefault,
        config: {
          apiKeySecret: secret,
          ...(baseUrl ? { baseUrl } : {}),
          ...(temperature.trim() ? { temperature: Number(temperature) } : {}),
        },
      };
      return existing
        ? api.patch<Judge>(`${path}/${existing.id}`, body)
        : api.post<Judge>(path, body);
    },
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["judges", projectId] });
      toast(existing ? "Judge saved" : "Judge added");
      onClose();
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;
  // Only fields this form draws are shown inline; any other field error stays in the callout,
  // so a rejected setting is never silently dropped.
  const inline = new Set([
    "name",
    "key",
    "model",
    "config/apiKeySecret",
    "config/baseUrl",
    "config/temperature",
  ]);
  const isInlineOnly =
    err !== null &&
    err.fieldErrors.length > 0 &&
    err.fieldErrors.every((e) => inline.has(e.field.replace(/^\//, "")));
  const temperatureProblem =
    temperature.trim() !== "" &&
    !(Number.isFinite(Number(temperature)) && Number(temperature) >= 0 && Number(temperature) <= 2)
      ? "Use a number from 0 to 2."
      : undefined;
  return (
    <Dialog
      open
      onClose={onClose}
      title={existing ? existing.name : "New judge"}
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="judge-form"
            className="btn btn-primary"
            disabled={!key || !model || temperatureProblem !== undefined || save.isPending}
            data-loading={save.isPending}
          >
            {existing ? "Save judge" : "Add judge"}
          </button>
        </>
      }
    >
      <form
        id="judge-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        {save.error && !isInlineOnly ? <ErrorCallout error={save.error} /> : null}
        <Field label="Name" error={err?.fieldError("name") ?? err?.fieldError("key")}>
          {(p) => (
            <input
              {...p}
              className="input"
              placeholder="Default judge"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <div className="form-row">
          <Field label="Provider">
            {(p) => (
              <select
                {...p}
                className="select"
                value={provider}
                onChange={(e) => {
                  const next = e.target.value as Judge["provider"];
                  setProvider(next);
                  setModel(MODELS[next]);
                  setSecret(next === "openai" ? "OPENAI_API_KEY" : "ANTHROPIC_API_KEY");
                }}
              >
                <option value="openai">OpenAI or compatible</option>
                <option value="anthropic">Anthropic</option>
              </select>
            )}
          </Field>
          <Field label="Model" error={err?.fieldError("model")}>
            {(p) => (
              <input
                {...p}
                className="input data"
                value={model}
                onChange={(e) => setModel(e.target.value)}
              />
            )}
          </Field>
        </div>
        <div className="form-row">
          <Field
            label="API key secret"
            hint="The name of a secret in Settings."
            error={err?.fieldError("config/apiKeySecret")}
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                value={secret}
                onChange={(e) => setSecret(e.target.value.toUpperCase())}
              />
            )}
          </Field>
          <Field
            label="Base URL"
            hint="Only for OpenAI-compatible servers, such as a local model."
            error={err?.fieldError("config/baseUrl")}
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                type="url"
                placeholder="https://api.openai.com/v1"
                value={baseUrl}
                onChange={(e) => setBaseUrl(e.target.value)}
              />
            )}
          </Field>
        </div>
        <Field
          label="Temperature"
          hint="0 to 2. Empty means 0, so the same answer scores the same way every time."
          error={temperatureProblem ?? err?.fieldError("config/temperature")}
        >
          {(p) => (
            <input
              {...p}
              className="input data judge-temperature"
              inputMode="decimal"
              placeholder="0"
              value={temperature}
              onChange={(e) => setTemperature(e.target.value)}
            />
          )}
        </Field>
        <label className="checkbox">
          <input
            type="checkbox"
            checked={isDefault}
            onChange={(e) => setDefault(e.target.checked)}
          />
          Use for every suite that does not name a judge
        </label>
      </form>
    </Dialog>
  );
}

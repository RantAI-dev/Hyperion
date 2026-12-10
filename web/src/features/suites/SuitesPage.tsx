import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { PageHead } from "../../components/Page";
import { ApiError, api } from "../../lib/api";
import { ago, slug } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { Suite, SuiteLevel, Target } from "../../lib/types";

export const LEVEL_LABEL: Record<SuiteLevel, string> = {
  platform: "Platform",
  org: "Organisation",
  agent: "Agent",
};

export function SuitesPage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const navigate = useNavigate();
  const [level, setLevel] = useState<SuiteLevel | "">("");
  useTopbar([{ label: "Suites" }]);
  const suites = useQuery({
    queryKey: ["suites", projectId, level],
    queryFn: () =>
      api.get<{ data: Suite[] }>(`/v1/projects/${projectId}/suites`, {
        level: level || undefined,
        limit: 200,
      }),
  });
  return (
    <>
      <PageHead
        title="Suites"
        description="Test cases and the checks on each answer. Platform and organisation suites are inherited by every agent below them; a required case cannot be switched off by an agent."
        actions={
          <>
            <Link to={`${base}/suites/import`} className="btn">
              Import tests
            </Link>
            <Link to={`${base}/suites/new`} className="btn btn-primary">
              New suite
            </Link>
          </>
        }
      />
      <div className="toolbar">
        <label className="visually-hidden" htmlFor="suite-level">
          Level
        </label>
        <select
          id="suite-level"
          className="select"
          value={level}
          onChange={(e) => setLevel(e.target.value as SuiteLevel | "")}
        >
          <option value="">Every level</option>
          <option value="platform">Platform</option>
          <option value="org">Organisation</option>
          <option value="agent">Agent</option>
        </select>
      </div>
      {suites.isPending ? (
        <SkeletonRows rows={6} />
      ) : suites.isError ? (
        <ErrorCallout error={suites.error} retry={() => suites.refetch()} />
      ) : suites.data.data.length === 0 ? (
        <Empty
          title="No suites yet"
          action={
            <Link to={`${base}/suites/new`} className="btn btn-primary">
              New suite
            </Link>
          }
        >
          Write cases here, keep them in your repository as YAML and push them with{" "}
          <code>hyperion suite push</code>, or{" "}
          <Link to={`${base}/suites/import`}>import a promptfoo or DeepEval file</Link>.
        </Empty>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Suite</th>
                <th>Level</th>
                <th className="num">Cases</th>
                <th>Runs on</th>
                <th>Source</th>
                <th>Updated</th>
              </tr>
            </thead>
            <tbody>
              {suites.data.data.map((s) => (
                <tr key={s.id} data-href onClick={() => navigate({ to: `${base}/suites/${s.id}` })}>
                  <td>
                    <Link to={`${base}/suites/${s.id}`} className="row-link">
                      {s.name}
                    </Link>
                    <div className="faint data">{s.key}</div>
                  </td>
                  <td>
                    {LEVEL_LABEL[s.level]}
                    {s.isAutoAttached ? <span className="faint"> (every agent)</span> : null}
                  </td>
                  <td className="num">{s.caseCount}</td>
                  <td>
                    {s.triggers.map((x) => x.replace("_", " ")).join(", ") || (
                      <span className="faint">By hand only</span>
                    )}
                  </td>
                  <td>{s.source === "code" ? "Repository" : "Edited here"}</td>
                  <td className="faint">{ago(s.updatedAt)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}

export function NewSuitePage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const search = useSearch({ strict: false }) as { targetId?: string };
  const navigate = useNavigate();
  const client = useQueryClient();
  const [form, setForm] = useState({
    name: "",
    key: "",
    description: "",
    level: (search.targetId ? "agent" : "org") as "org" | "agent",
    targetId: search.targetId ?? "",
    parentSuiteId: "",
    isAutoAttached: false,
    minPassRate: "0.9",
  });
  useTopbar([{ label: "Suites", to: `${base}/suites` }, { label: "New suite" }]);
  const targets = useQuery({
    queryKey: ["targets-all", projectId],
    queryFn: () => api.get<{ data: Target[] }>(`/v1/projects/${projectId}/targets`, { limit: 200 }),
  });
  const parents = useQuery({
    queryKey: ["suites", projectId, "parents"],
    queryFn: () => api.get<{ data: Suite[] }>(`/v1/projects/${projectId}/suites`, { limit: 200 }),
  });
  const create = useMutation({
    mutationFn: () =>
      api.post<Suite>(`/v1/projects/${projectId}/suites`, {
        key: form.key,
        name: form.name,
        description: form.description,
        level: form.level,
        targetId: form.level === "agent" ? form.targetId : null,
        parentSuiteId: form.parentSuiteId || null,
        isAutoAttached: form.level === "org" ? form.isAutoAttached : false,
        gate: form.minPassRate ? { minPassRate: Number(form.minPassRate) } : {},
      }),
    onSuccess: (suite) => {
      client.invalidateQueries({ queryKey: ["suites", projectId] });
      navigate({ to: `${base}/suites/${suite.id}` });
    },
  });
  const err = create.error instanceof ApiError ? create.error : null;
  const set = (key: keyof typeof form, value: string | boolean) =>
    setForm((f) => ({ ...f, [key]: value }));
  return (
    <div className="form-page">
      <PageHead
        title="New suite"
        description="A suite is a set of cases. Add cases after it exists, or push the whole suite from YAML."
      />
      <form
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        {create.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={create.error} />
        ) : null}
        <div className="form-row">
          <Field label="Name" error={err?.fieldError("name")}>
            {(p) => (
              <input
                {...p}
                className="input"
                value={form.name}
                onChange={(e) =>
                  setForm((f) => ({
                    ...f,
                    name: e.target.value,
                    key: slug(e.target.value),
                  }))
                }
              />
            )}
          </Field>
          <Field label="Key" error={err?.fieldError("key")}>
            {(p) => (
              <input
                {...p}
                className="input data"
                value={form.key}
                onChange={(e) => set("key", e.target.value)}
              />
            )}
          </Field>
        </div>
        <Field label="Description">
          {(p) => (
            <input
              {...p}
              className="input"
              value={form.description}
              onChange={(e) => set("description", e.target.value)}
            />
          )}
        </Field>
        <fieldset className="choice">
          <legend className="field-label">Who it applies to</legend>
          <label className="choice-option" data-checked={form.level === "agent"}>
            <input
              type="radio"
              checked={form.level === "agent"}
              onChange={() => set("level", "agent")}
            />
            <span>
              <strong>One agent</strong>
              <span className="muted">Cases specific to what this agent does.</span>
            </span>
          </label>
          <label className="choice-option" data-checked={form.level === "org"}>
            <input
              type="radio"
              checked={form.level === "org"}
              onChange={() => set("level", "org")}
            />
            <span>
              <strong>The whole organisation</strong>
              <span className="muted">
                Company rules, banned topics, brand voice. Agent suites can extend it.
              </span>
            </span>
          </label>
        </fieldset>
        {form.level === "agent" ? (
          <Field label="Agent" error={err?.fieldError("targetId")}>
            {(p) => (
              <select
                {...p}
                className="select"
                value={form.targetId}
                onChange={(e) => set("targetId", e.target.value)}
              >
                <option value="">Choose an agent</option>
                {(targets.data?.data ?? []).map((t) => (
                  <option key={t.id} value={t.id}>
                    {t.name}
                  </option>
                ))}
              </select>
            )}
          </Field>
        ) : (
          <label className="checkbox">
            <input
              type="checkbox"
              checked={form.isAutoAttached}
              onChange={(e) => set("isAutoAttached", e.target.checked)}
            />
            Run it on every agent in this organisation
          </label>
        )}
        <Field
          label="Extends"
          hint="Inherit the cases of a broader suite. Its required cases always run."
        >
          {(p) => (
            <select
              {...p}
              className="select"
              value={form.parentSuiteId}
              onChange={(e) => set("parentSuiteId", e.target.value)}
            >
              <option value="">Nothing</option>
              {(parents.data?.data ?? [])
                .filter((s) => s.level !== "agent")
                .map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name} ({LEVEL_LABEL[s.level]})
                  </option>
                ))}
            </select>
          )}
        </Field>
        <Field
          label="Gate: minimum pass rate"
          hint="A run below this fails the gate. Leave empty for no minimum."
          error={err?.fieldError("gate/minPassRate")}
        >
          {(p) => (
            <input
              {...p}
              className="input"
              inputMode="decimal"
              style={{ maxWidth: "8rem" }}
              value={form.minPassRate}
              onChange={(e) => set("minPassRate", e.target.value)}
            />
          )}
        </Field>
        <div className="form-actions">
          <button
            type="button"
            className="btn btn-ghost"
            onClick={() => navigate({ to: `${base}/suites` })}
          >
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            data-loading={create.isPending}
            disabled={create.isPending || !form.name || (form.level === "agent" && !form.targetId)}
          >
            Create suite
          </button>
        </div>
      </form>
    </div>
  );
}

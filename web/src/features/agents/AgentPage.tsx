import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import { useMemo, useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { Interval } from "../../components/Interval";
import { GateMark, RunStatusMark } from "../../components/Mark";
import { PageHead, Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { type ChartColumn, VersionChart } from "../../components/VersionChart";
import { ApiError, api, idempotencyKey } from "../../lib/api";
import { cost, ms, when } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { Run, Suite, Target, TargetVersion, VersionQuality } from "../../lib/types";
import { configFromDraft, draftFromTarget, TargetFields } from "./TargetForm";

type Tab = "quality" | "suites" | "settings";

export function AgentPage() {
  const projectId = useProjectId();
  const { targetId } = useParams({ strict: false }) as { targetId: string };
  const base = `/p/${projectId}`;
  const [tab, setTab] = useState<Tab>("quality");
  const [isPublishing, setPublishing] = useState(false);
  const target = useQuery({
    queryKey: ["target", targetId],
    queryFn: () => api.get<Target>(`/v1/projects/${projectId}/targets/${targetId}`),
  });
  useTopbar([{ label: "Agents", to: `${base}/agents` }, { label: target.data?.name ?? "Agent" }]);

  if (target.isPending) return <SkeletonRows rows={8} />;
  if (target.isError) return <ErrorCallout error={target.error} retry={() => target.refetch()} />;
  const t = target.data;

  return (
    <>
      <PageHead
        title={t.name}
        description={t.description || <span className="data">{t.key}</span>}
        actions={
          <>
            <Link className="btn" to={`/p/${t.projectId}/playground`} search={{ targetId: t.id }}>
              Try in the playground
            </Link>
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => setPublishing(true)}
              disabled={isPublishing}
            >
              Publish version
            </button>
          </>
        }
      />
      {isPublishing ? <PublishForm target={t} onDone={() => setPublishing(false)} /> : null}
      <div className="tabs" role="tablist">
        {(
          [
            ["quality", "Quality"],
            ["suites", "Suites"],
            ["settings", "Connection"],
          ] as const
        ).map(([id, label]) => (
          <button
            key={id}
            type="button"
            role="tab"
            className="tab"
            aria-selected={tab === id}
            onClick={() => setTab(id)}
          >
            {label}
          </button>
        ))}
      </div>
      {tab === "quality" ? <QualityTab target={t} base={base} /> : null}
      {tab === "suites" ? <SuitesTab target={t} base={base} /> : null}
      {tab === "settings" ? <SettingsTab target={t} /> : null}
    </>
  );
}

function QualityTab({ target, base }: { target: Target; base: string }) {
  const projectId = target.projectId;
  const quality = useQuery({
    queryKey: ["quality", target.id],
    queryFn: () =>
      api.get<{ data: VersionQuality[] }>(
        `/v1/projects/${projectId}/targets/${target.id}/quality`,
        { limit: 24 },
      ),
    refetchInterval: (q) =>
      q.state.data?.data.some((v) =>
        v.runs.some((r) => r.status === "queued" || r.status === "running"),
      )
        ? 4000
        : false,
  });
  const suites = useMemo(() => {
    const keys = new Map<string, string>();
    for (const v of quality.data?.data ?? [])
      for (const r of v.runs) keys.set(r.suiteId, r.suiteKey);
    return [...keys.entries()];
  }, [quality.data]);
  const [suiteId, setSuiteId] = useState<string | null>(null);
  const activeSuite = suiteId ?? suites[0]?.[0] ?? null;
  const gate = useQuery({
    queryKey: ["suite", activeSuite],
    queryFn: () => api.get<Suite>(`/v1/projects/${projectId}/suites/${activeSuite}`),
    enabled: Boolean(activeSuite),
  });
  const [selected, setSelected] = useState<string | null>(null);

  if (quality.isPending) return <SkeletonRows rows={6} height="2rem" />;
  if (quality.isError)
    return <ErrorCallout error={quality.error} retry={() => quality.refetch()} />;
  const versions = [...quality.data.data].reverse();
  if (versions.length === 0) {
    return (
      <Empty title="No versions published yet">
        Publish a version to record what changed (model, prompts, tools, knowledge) and run every
        attached suite against it. From a host platform, call{" "}
        <code>POST /v1/projects/…/targets/{target.key}/versions</code> on each publish.
      </Empty>
    );
  }
  const columns: ChartColumn[] = versions.map((v) => {
    const run = v.runs.find((r) => r.suiteId === activeSuite) ?? null;
    return {
      id: v.version.id,
      version: v.version.version,
      label: v.version.label,
      publishedAt: v.version.publishedAt,
      changeKinds: v.version.changeKinds,
      passRate: run?.passRate ?? null,
      ciLow: run?.ciLow ?? null,
      ciHigh: run?.ciHigh ?? null,
      costMicroUsd: run?.costMicroUsd ?? null,
      isCostPartial: run?.isCostPartial ?? false,
      latencyP95Ms: run?.latencyP95Ms ?? null,
      regressed: run?.regressed ?? 0,
      isRunning: run?.status === "running" || run?.status === "queued",
    };
  });
  const selectedId = selected ?? columns.at(-1)?.id ?? null;
  const selectedVersion = versions.find((v) => v.version.id === selectedId);

  return (
    <>
      <Section
        title="Pass rate by version"
        description="Dots are pass rates with their 95% interval. Triangles mark versions where a case got worse. The red line is the gate's minimum."
        actions={
          suites.length > 1 ? (
            <select
              className="select"
              style={{ width: "auto" }}
              aria-label="Suite"
              value={activeSuite ?? ""}
              onChange={(e) => setSuiteId(e.target.value)}
            >
              {suites.map(([id, key]) => (
                <option key={id} value={id}>
                  {key}
                </option>
              ))}
            </select>
          ) : null
        }
      >
        <VersionChart
          columns={columns}
          threshold={gate.data?.gate.minPassRate ?? null}
          selectedId={selectedId}
          onSelect={setSelected}
        />
      </Section>
      {selectedVersion ? <VersionDetail quality={selectedVersion} base={base} /> : null}
    </>
  );
}

function VersionDetail({ quality, base }: { quality: VersionQuality; base: string }) {
  const v = quality.version;
  const navigate = useNavigate();
  return (
    <div className="split">
      <Section title={`Runs on v${v.version}`}>
        {quality.runs.length === 0 ? (
          <p className="muted">
            No suite ran on this version. Attach a suite whose triggers include publishing.
          </p>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Suite</th>
                  <th>Status</th>
                  <th>Pass rate (95% interval)</th>
                  <th className="num">Worse</th>
                  <th className="num">Better</th>
                  <th>Gate</th>
                  <th className="num">p95</th>
                  <th className="num">Cost</th>
                </tr>
              </thead>
              <tbody>
                {quality.runs.map((r) => (
                  <tr
                    key={r.runId}
                    data-href
                    onClick={() => navigate({ to: `${base}/runs/${r.runId}` })}
                  >
                    <td>
                      <Link to={`${base}/runs/${r.runId}`} className="row-link data">
                        {r.suiteKey}
                      </Link>
                    </td>
                    <td>
                      <RunStatusMark status={r.status} />
                    </td>
                    <td>
                      <Interval value={r.passRate} low={r.ciLow} high={r.ciHigh} />
                    </td>
                    <td className="num">
                      <span className="delta" data-dir={r.regressed > 0 ? "down" : "flat"}>
                        {r.regressed}
                      </span>
                    </td>
                    <td className="num">
                      <span className="delta" data-dir={r.improved > 0 ? "up" : "flat"}>
                        {r.improved}
                      </span>
                    </td>
                    <td>
                      <GateMark isPassed={r.gateIsPassed} />
                    </td>
                    <td className="num">{ms(r.latencyP95Ms)}</td>
                    <td className="num">{cost(r.costMicroUsd, r.isCostPartial)}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Section>
      <aside className="panel">
        <div className="panel-head">
          <h3>What changed in v{v.version}</h3>
        </div>
        <div className="panel-body">
          <dl className="facts">
            <dt>Label</dt>
            <dd>{v.label || <span className="faint">None</span>}</dd>
            <dt>Published</dt>
            <dd>{when(v.publishedAt)}</dd>
            <dt>Change</dt>
            <dd>
              {v.changeKinds.length > 0 ? (
                v.changeKinds.map((k) => (
                  <span key={k} className="tag" style={{ marginRight: 4 }}>
                    {k.replace("_", " ")}
                  </span>
                ))
              ) : (
                <span className="faint">Not recorded</span>
              )}
            </dd>
            <dt>Model</dt>
            <dd className="data">{v.model ?? <span className="faint">Not recorded</span>}</dd>
            <dt>Prompts</dt>
            <dd className="data">
              {Object.keys(v.promptRevisions).length > 0 ? (
                Object.entries(v.promptRevisions).map(([k, rev]) => (
                  <div key={k}>
                    {k}@{rev}
                  </div>
                ))
              ) : (
                <span className="faint">Not recorded</span>
              )}
            </dd>
            <dt>Knowledge</dt>
            <dd className="data">
              {v.kbSnapshotHash ? (
                v.kbSnapshotHash.slice(0, 16)
              ) : (
                <span className="faint">Not recorded</span>
              )}
            </dd>
          </dl>
        </div>
      </aside>
    </div>
  );
}

const CHANGE_KINDS = [
  ["model_change", "Model"],
  ["prompt_change", "Prompts"],
  ["knowledge_update", "Knowledge base"],
] as const;

function PublishForm({ target, onDone }: { target: Target; onDone: () => void }) {
  const client = useQueryClient();
  const toast = useToast();
  const [label, setLabel] = useState("");
  const [model, setModel] = useState(target.latestVersion?.model ?? "");
  const [kinds, setKinds] = useState<string[]>([]);
  const publish = useMutation({
    mutationFn: () =>
      api.post<{ version: TargetVersion; runs: Run[] }>(
        `/v1/projects/${target.projectId}/targets/${target.id}/versions`,
        { label, model: model || null, changeKinds: ["publish", ...kinds] },
        idempotencyKey(),
      ),
    onSuccess: (res) => {
      toast(
        res.runs.length > 0
          ? `Published v${res.version.version}. ${res.runs.length} ${res.runs.length === 1 ? "run" : "runs"} queued.`
          : `Published v${res.version.version}. No suite runs on publish yet.`,
      );
      client.invalidateQueries({ queryKey: ["quality", target.id] });
      client.invalidateQueries({ queryKey: ["target", target.id] });
      onDone();
    },
  });
  return (
    <form
      className="panel panel-body form-grid"
      onSubmit={(e) => {
        e.preventDefault();
        publish.mutate();
      }}
    >
      <h2>Publish v{(target.latestVersion?.version ?? 0) + 1}</h2>
      {publish.error ? <ErrorCallout error={publish.error} /> : null}
      <div className="form-row">
        <Field
          label="Label"
          hint="What people will call this version, such as 'refund flow rewrite'."
        >
          {(p) => (
            <input
              {...p}
              className="input"
              value={label}
              onChange={(e) => setLabel(e.target.value)}
            />
          )}
        </Field>
        <Field label="Model">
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
      <fieldset
        className="choice"
        style={{ gridTemplateColumns: "repeat(auto-fit, minmax(10rem, 1fr))" }}
      >
        <legend className="field-label">What changed</legend>
        {CHANGE_KINDS.map(([id, text]) => (
          <label key={id} className="checkbox">
            <input
              type="checkbox"
              checked={kinds.includes(id)}
              onChange={(e) =>
                setKinds((all) => (e.target.checked ? [...all, id] : all.filter((k) => k !== id)))
              }
            />
            {text}
          </label>
        ))}
      </fieldset>
      <div className="form-actions">
        <button type="button" className="btn btn-ghost" onClick={onDone}>
          Cancel
        </button>
        <button
          type="submit"
          className="btn btn-primary"
          data-loading={publish.isPending}
          disabled={publish.isPending}
        >
          Publish and run suites
        </button>
      </div>
    </form>
  );
}

function SuitesTab({ target, base }: { target: Target; base: string }) {
  const suites = useQuery({
    queryKey: ["suites", target.projectId, target.id],
    queryFn: () =>
      api.get<{ data: Suite[] }>(`/v1/projects/${target.projectId}/suites`, {
        targetId: target.id,
      }),
  });
  const navigate = useNavigate();
  if (suites.isPending) return <SkeletonRows rows={4} />;
  if (suites.isError) return <ErrorCallout error={suites.error} retry={() => suites.refetch()} />;
  return (
    <Section
      title="Suites that run on this agent"
      description="The agent's own suites, plus organisation and platform suites it inherits."
      actions={
        <Link to={`${base}/suites/new`} search={{ targetId: target.id }} className="btn btn-sm">
          New suite
        </Link>
      }
    >
      {suites.data.data.length === 0 ? (
        <Empty title="No suites yet">
          Create a suite of test cases for this agent, or push one from your repository with{" "}
          <code>hyperion suite push</code>.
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
                    {s.level === "agent"
                      ? "This agent"
                      : s.level === "org"
                        ? "Organisation"
                        : "Platform"}
                  </td>
                  <td className="num">{s.caseCount}</td>
                  <td>{s.triggers.map((x) => x.replace("_", " ")).join(", ")}</td>
                  <td>{s.source === "code" ? "Repository" : "Edited here"}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
    </Section>
  );
}

function SettingsTab({ target }: { target: Target }) {
  const client = useQueryClient();
  const toast = useToast();
  const [draft, setDraft] = useState(() => draftFromTarget(target));
  const [isRedteamAllowed, setRedteam] = useState(target.isRedteamAllowed);
  const [bodyError, setBodyError] = useState<string>();
  const save = useMutation({
    mutationFn: (patch: Record<string, unknown>) =>
      api.patch<Target>(`/v1/projects/${target.projectId}/targets/${target.id}`, patch),
    onSuccess: (t) => {
      client.setQueryData(["target", target.id], t);
      toast("Agent saved.");
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;
  return (
    <form
      className="form-page"
      onSubmit={(e) => {
        e.preventDefault();
        const { config, bodyError: bad } = configFromDraft(draft);
        setBodyError(bad);
        if (!bad)
          save.mutate({
            name: draft.name,
            description: draft.description,
            config,
            isRedteamAllowed,
          });
      }}
    >
      {save.error && !(err && err.fieldErrors.length > 0) ? (
        <ErrorCallout error={save.error} />
      ) : null}
      <TargetFields
        draft={draft}
        onChange={setDraft}
        projectId={target.projectId}
        isNew={false}
        errors={{
          name: err?.fieldError("name"),
          url: err?.fieldError("config/url"),
          body: bodyError,
        }}
      />
      <label className="choice-option" data-checked={isRedteamAllowed}>
        <input
          type="checkbox"
          checked={isRedteamAllowed}
          onChange={(e) => setRedteam(e.target.checked)}
        />
        <span>
          <strong>Allow red-team scans against this agent</strong>
          <span className="muted">
            Scans send adversarial messages: prompt injection, jailbreaks, requests for personal
            data. Only allow this for an agent you own, ideally a staging deployment.
          </span>
        </span>
      </label>
      <div className="form-actions">
        <button
          type="button"
          className="btn btn-danger"
          onClick={() => save.mutate({ isArchived: !target.isArchived })}
          disabled={save.isPending}
        >
          {target.isArchived ? "Restore agent" : "Archive agent"}
        </button>
        <button
          type="submit"
          className="btn btn-primary"
          data-loading={save.isPending}
          disabled={save.isPending}
        >
          Save changes
        </button>
      </div>
    </form>
  );
}

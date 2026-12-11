import { useMutation, useQuery } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useEffect, useState } from "react";
import { useTopbar } from "../../app/Shell";
import { CodeBlock } from "../../components/CodeBlock";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { OneTimeSecret } from "../../components/OneTimeSecret";
import { PageHead } from "../../components/Page";
import { api } from "../../lib/api";
import { ago, truncate } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import { useMe, useProject } from "../../lib/session";
import type { ApiKey, Page, Trace } from "../../lib/types";
import { firstArrival } from "./firstTrace";
import { DOCS_BASE, endpointOf, FRAMEWORKS } from "./frameworks";

/** Send a framework's traces to this project: install, a key, the exporter, then the first trace. */
export function ConnectPage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const me = useMe();
  const project = useProject(projectId);
  const [frameworkId, setFrameworkId] = useState(FRAMEWORKS[0]?.id ?? "");
  const framework = FRAMEWORKS.find((f) => f.id === frameworkId) ?? FRAMEWORKS[0];
  const endpoint = endpointOf(window.location.origin);
  useTopbar([{ label: "Traces", to: `${base}/traces` }, { label: "Connect an agent" }]);

  if (me.isPending || project.isPending) return <SkeletonRows rows={8} />;
  if (project.isError)
    return <ErrorCallout error={project.error} retry={() => project.refetch()} />;
  if (!framework) return null;
  const role = me.data?.orgs.find((o) => o.org.id === project.data.orgId)?.role;
  const isAdmin = role === "owner" || role === "admin";
  return (
    <>
      <PageHead
        title="Connect an agent"
        description={`Send your agent's OpenTelemetry traces to ${project.data.name}. Hyperion's tests read a recorded export from each framework below, so these steps are known to work.`}
      />
      <ol className="setup-steps">
        <li>
          <h2>Your framework</h2>
          <fieldset className="choice choice-grid">
            <legend className="visually-hidden">Framework</legend>
            {FRAMEWORKS.map((f) => (
              <label key={f.id} className="choice-option" data-checked={f.id === framework.id}>
                <input
                  type="radio"
                  name="framework"
                  checked={f.id === framework.id}
                  onChange={() => setFrameworkId(f.id)}
                />
                <span>
                  <strong>{f.name}</strong>
                  <span className="muted">{f.via}</span>
                </span>
              </label>
            ))}
          </fieldset>
          <p className="muted">
            Something else? Any OTLP/HTTP exporter works: send to <code>{endpoint}</code> with{" "}
            <code>Authorization: Bearer</code> and an ingest key.
          </p>
        </li>
        <li>
          <h2>Install</h2>
          <CodeBlock code={framework.install} label="install command" />
          {framework.env ? (
            <>
              <p>Set this too, or the spans carry token counts but no message text:</p>
              <CodeBlock code={`export ${framework.env}`} label="environment variable" />
            </>
          ) : null}
        </li>
        <li>
          <h2>An ingest key</h2>
          <IngestKey projectId={projectId} frameworkName={framework.name} isAdmin={isAdmin} />
        </li>
        <li>
          <h2>Export to Hyperion</h2>
          <p>Run this once at startup, before your agent's first call.</p>
          <CodeBlock code={framework.exporter(endpoint)} label="exporter setup" />
        </li>
        <li>
          <h2>Conversations and users</h2>
          <p>
            Optional. With these ids, turns are grouped into conversations, and cost and feedback
            are counted per user.
          </p>
          <CodeBlock code={framework.identity} label="session and user setup" />
          <p className="muted">
            The full guide, with what each span becomes, is{" "}
            <a href={`${DOCS_BASE}${framework.doc}`} target="_blank" rel="noreferrer">
              {framework.name} in the integration docs
            </a>
            .
          </p>
        </li>
        <li>
          <h2>Run your agent</h2>
          <FirstTrace projectId={projectId} />
        </li>
      </ol>
    </>
  );
}

function IngestKey({
  projectId,
  frameworkName,
  isAdmin,
}: {
  projectId: string;
  frameworkName: string;
  isAdmin: boolean;
}) {
  const [created, setCreated] = useState<{ apiKey: ApiKey; secret: string } | null>(null);
  const [kept, setKept] = useState<string | null>(null);
  const create = useMutation({
    mutationFn: () =>
      api.post<{ apiKey: ApiKey; secret: string }>(`/v1/projects/${projectId}/api-keys`, {
        name: `${frameworkName} traces`,
        scopes: ["ingest"],
      }),
    onSuccess: setCreated,
  });
  if (!isAdmin) {
    return (
      <p>
        Ask an owner or admin of this organisation for a project key with the ingest scope, and set
        it as <code>HYPERION_INGEST_KEY</code> where your agent runs.
      </p>
    );
  }
  return (
    <>
      {kept ? (
        <p>
          Created <span className="data">{kept}</span>. Set it as <code>HYPERION_INGEST_KEY</code>{" "}
          where your agent runs.
        </p>
      ) : (
        <>
          <p>
            A key that can only send traces to this project. Set it as{" "}
            <code>HYPERION_INGEST_KEY</code> where your agent runs.
          </p>
          <div>
            <button
              type="button"
              className="btn btn-primary"
              disabled={create.isPending}
              data-loading={create.isPending}
              onClick={() => create.mutate()}
            >
              Create an ingest key
            </button>
          </div>
        </>
      )}
      {create.error ? <ErrorCallout error={create.error} /> : null}
      {created ? (
        <OneTimeSecret
          title={`Ingest key ${created.apiKey.name}`}
          secret={created.secret}
          onClose={() => {
            setKept(created.apiKey.name);
            setCreated(null);
          }}
        >
          <CodeBlock
            code={`export HYPERION_INGEST_KEY=${created.secret}`}
            label="environment variable"
          />
        </OneTimeSecret>
      ) : null}
    </>
  );
}

/** Polls for the newest trace until one arrives that was not there when the page opened. */
function FirstTrace({ projectId }: { projectId: string }) {
  const base = `/p/${projectId}`;
  const [baseline, setBaseline] = useState<string | null | undefined>(undefined);
  const [arrived, setArrived] = useState<Trace | null>(null);
  const newest = useQuery({
    queryKey: ["connect-newest-trace", projectId],
    queryFn: () => api.get<Page<Trace>>(`/v1/projects/${projectId}/traces`, { limit: 1 }),
    refetchInterval: arrived ? false : 3000,
  });
  const latest = newest.data?.data[0];
  useEffect(() => {
    if (!newest.isSuccess) return;
    if (baseline === undefined) setBaseline(latest?.id ?? null);
    else setArrived((now) => now ?? firstArrival(baseline, latest));
  }, [newest.isSuccess, latest, baseline]);
  return (
    <section className="setup-wait" aria-live="polite" data-done={arrived ? true : undefined}>
      {arrived ? (
        <>
          <p>
            <strong>Your first trace arrived</strong>{" "}
            <span className="muted">
              {truncate(arrived.name || "Untitled", 60)}, started {ago(arrived.startedAt)}.
            </span>
          </p>
          <Link to={`${base}/traces/${arrived.traceId}`} className="btn btn-primary">
            Open the trace
          </Link>
        </>
      ) : newest.isError ? (
        <ErrorCallout error={newest.error} retry={() => newest.refetch()} />
      ) : (
        <p>
          <span className="setup-pulse" aria-hidden="true" />
          Waiting for a trace. Run your agent once; it shows here within a few seconds of the
          exporter's next flush.
        </p>
      )}
    </section>
  );
}

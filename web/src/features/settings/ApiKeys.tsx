import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { OneTimeSecret } from "../../components/OneTimeSecret";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { ago } from "../../lib/format";
import type { ApiKey, Scope } from "../../lib/types";

const SCOPES: [Scope, string, string][] = [
  ["ingest", "Send traces and feedback", "For your production services."],
  ["read", "Read results", "Dashboards, reports, the embed backend."],
  ["write", "Run suites and push changes", "For CI: suite push, eval run, gate."],
  ["admin", "Manage the project", "Keys, secrets, members. Rarely needed."],
];

export function ApiKeys({ projectId }: { projectId: string }) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/projects/${projectId}/api-keys`;
  const [name, setName] = useState("");
  const [scopes, setScopes] = useState<Scope[]>(["ingest"]);
  const [created, setCreated] = useState<{ apiKey: ApiKey; secret: string } | null>(null);
  const keys = useQuery({
    queryKey: ["api-keys", projectId],
    queryFn: () => api.get<{ data: ApiKey[] }>(path),
  });
  const create = useMutation({
    mutationFn: () => api.post<{ apiKey: ApiKey; secret: string }>(path, { name, scopes }),
    onSuccess: (result) => {
      client.invalidateQueries({ queryKey: ["api-keys", projectId] });
      setCreated(result);
      setName("");
    },
  });
  const revoke = useMutation({
    mutationFn: (id: string) => api.del(`${path}/${id}`),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["api-keys", projectId] });
      toast("Key revoked");
    },
  });
  const err = create.error instanceof ApiError ? create.error : null;
  const active = (keys.data?.data ?? []).filter((k) => !k.revokedAt);
  return (
    <>
      <Section
        title="API keys"
        description="Keys for services and CI. Each key works only in this project and only for the scopes it was given."
      >
        {keys.isPending ? (
          <SkeletonRows rows={3} />
        ) : keys.isError ? (
          <ErrorCallout error={keys.error} retry={() => keys.refetch()} />
        ) : active.length === 0 ? (
          <p className="faint">No keys yet.</p>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Key</th>
                  <th>Can</th>
                  <th>Last used</th>
                  <th>
                    <span className="visually-hidden">Action</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {active.map((k) => (
                  <tr key={k.id}>
                    <td>{k.name}</td>
                    <td className="data">{k.prefix}…</td>
                    <td>{k.scopes.join(", ")}</td>
                    <td className="faint">{k.lastUsedAt ? ago(k.lastUsedAt) : "Never"}</td>
                    <td className="num">
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost btn-danger"
                        disabled={revoke.isPending}
                        onClick={() => {
                          if (
                            window.confirm(
                              `Revoke ${k.name}? Anything using it stops working at once.`,
                            )
                          )
                            revoke.mutate(k.id);
                        }}
                      >
                        Revoke
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {revoke.error ? <ErrorCallout error={revoke.error} /> : null}
      </Section>
      <form
        className="form-grid form-narrow"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        <h3 className="form-title">Create a key</h3>
        {create.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={create.error} />
        ) : null}
        <Field
          label="Name"
          hint="Where it will be used, so you know what breaks if you revoke it."
          error={err?.fieldError("name")}
        >
          {(p) => (
            <input
              {...p}
              className="input"
              placeholder="checkout-service production"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <fieldset className="fieldset">
          <legend className="field-label">It can</legend>
          {SCOPES.map(([id, label, hint]) => (
            <label key={id} className="checkbox checkbox-block">
              <input
                type="checkbox"
                checked={scopes.includes(id)}
                onChange={(e) =>
                  setScopes((s) => (e.target.checked ? [...s, id] : s.filter((x) => x !== id)))
                }
              />
              <span>
                <strong>{label}</strong>
                <span className="muted">{hint}</span>
              </span>
            </label>
          ))}
        </fieldset>
        <div className="form-actions">
          <button
            type="submit"
            className="btn btn-primary"
            data-loading={create.isPending}
            disabled={create.isPending || !name.trim() || scopes.length === 0}
          >
            Create key
          </button>
        </div>
      </form>
      {created ? (
        <OneTimeSecret
          title={`Key ${created.apiKey.name}`}
          secret={created.secret}
          onClose={() => setCreated(null)}
        >
          {created.apiKey.scopes.includes("ingest") ? (
            <pre className="code">{`OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=${window.location.origin}/otlp/v1/traces
OTEL_EXPORTER_OTLP_HEADERS=Authorization=Bearer%20${created.secret}`}</pre>
          ) : (
            <pre className="code">{`export HYPERION_URL=${window.location.origin}
export HYPERION_API_KEY=${created.secret}
hyperion eval run hyperion/support.suite.yaml --gate`}</pre>
          )}
        </OneTimeSecret>
      ) : null}
    </>
  );
}

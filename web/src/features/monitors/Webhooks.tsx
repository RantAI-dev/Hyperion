import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { OneTimeSecret } from "../../components/OneTimeSecret";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { ago } from "../../lib/format";
import type { Webhook } from "../../lib/types";

const EVENTS: [string, string][] = [
  ["run.completed", "A run finished"],
  ["run.regressed", "A run regressed against the previous version"],
  ["slo.breached", "An objective was missed"],
  ["slo.recovered", "An objective recovered"],
  ["redteam.finding_found", "A red-team scan found something"],
  ["feedback.received", "A user gave feedback"],
];

export function Webhooks({ projectId }: { projectId: string }) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/projects/${projectId}/webhooks`;
  const [url, setUrl] = useState("");
  const [events, setEvents] = useState<string[]>(["run.regressed", "slo.breached"]);
  const [created, setCreated] = useState<{ webhook: Webhook; secret: string } | null>(null);
  const hooks = useQuery({
    queryKey: ["webhooks", projectId],
    queryFn: () => api.get<{ data: Webhook[] }>(path),
  });
  const refresh = () => client.invalidateQueries({ queryKey: ["webhooks", projectId] });
  const create = useMutation({
    mutationFn: () =>
      api.post<{ webhook: Webhook; secret: string }>(path, {
        url,
        eventTypes: events,
        isEnabled: true,
      }),
    onSuccess: (result) => {
      refresh();
      setCreated(result);
      setUrl("");
    },
  });
  const test = useMutation({
    mutationFn: (id: string) => api.post(`${path}/${id}/test`),
    onSuccess: () => toast("Test event sent"),
    onError: (e) =>
      toast(e instanceof ApiError ? e.message : "The test event could not be sent.", "error"),
  });
  const remove = useMutation({
    mutationFn: (id: string) => api.del(`${path}/${id}`),
    onSuccess: () => {
      refresh();
      toast("Webhook deleted");
    },
  });
  const err = create.error instanceof ApiError ? create.error : null;
  return (
    <>
      <Section
        title="Webhooks"
        description="Each call is signed: X-Hyperion-Signature carries an HMAC-SHA256 of the timestamp and body. A failed call is retried a few times, waiting longer before each attempt."
      >
        {hooks.isPending ? (
          <SkeletonRows rows={2} />
        ) : hooks.isError ? (
          <ErrorCallout error={hooks.error} retry={() => hooks.refetch()} />
        ) : hooks.data.data.length === 0 ? (
          <p className="faint">No webhooks yet.</p>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Endpoint</th>
                  <th>Events</th>
                  <th>Added</th>
                  <th>
                    <span className="visually-hidden">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {hooks.data.data.map((h) => (
                  <tr key={h.id}>
                    <td className="data">{h.url}</td>
                    <td className="muted">{h.eventTypes.join(", ")}</td>
                    <td className="faint">{ago(h.createdAt)}</td>
                    <td className="num">
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        disabled={test.isPending}
                        onClick={() => test.mutate(h.id)}
                      >
                        Send test
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost btn-danger"
                        disabled={remove.isPending}
                        onClick={() => {
                          if (window.confirm(`Stop sending events to ${h.url}?`))
                            remove.mutate(h.id);
                        }}
                      >
                        Delete
                      </button>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {remove.error ? <ErrorCallout error={remove.error} /> : null}
      </Section>
      <form
        className="form-grid form-narrow"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        <h3 className="form-title">Add a webhook</h3>
        {create.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={create.error} />
        ) : null}
        <Field
          label="Endpoint URL"
          hint="HTTPS. Slack, Lark and Teams incoming-webhook URLs work too."
          error={err?.fieldError("url")}
        >
          {(p) => (
            <input
              {...p}
              className="input data"
              type="url"
              placeholder="https://hooks.example.com/hyperion"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
            />
          )}
        </Field>
        <fieldset className="fieldset">
          <legend className="field-label">Send when</legend>
          {EVENTS.map(([id, label]) => (
            <label key={id} className="checkbox">
              <input
                type="checkbox"
                checked={events.includes(id)}
                onChange={(e) =>
                  setEvents((x) => (e.target.checked ? [...x, id] : x.filter((v) => v !== id)))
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
            data-loading={create.isPending}
            disabled={create.isPending || !url.startsWith("http") || events.length === 0}
          >
            Add webhook
          </button>
        </div>
      </form>
      {created ? (
        <OneTimeSecret
          title="Signing secret"
          secret={created.secret}
          onClose={() => setCreated(null)}
        >
          <p className="muted">
            Verify each call: compute HMAC-SHA256 of <code>t.body</code> with this secret and
            compare it with <code>v1</code> in the signature header.
          </p>
        </OneTimeSecret>
      ) : null}
    </>
  );
}

import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { OneTimeSecret } from "../../components/OneTimeSecret";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { ago } from "../../lib/format";
import type { EmbedKey } from "../../lib/types";

/**
 * Embedding Hyperion inside a host product: the host's backend signs a short-lived token with an
 * embed key, and its frontend renders <hyperion-*> components with that token.
 */
export function Embedding({ orgId, projectId }: { orgId: string; projectId: string }) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/orgs/${orgId}/embed-keys`;
  const [name, setName] = useState("");
  const [sites, setSites] = useState("");
  const [created, setCreated] = useState<{ embedKey: EmbedKey; secret: string } | null>(null);
  const keys = useQuery({
    queryKey: ["embed-keys", orgId],
    queryFn: () => api.get<{ data: EmbedKey[] }>(path),
  });
  const create = useMutation({
    mutationFn: () =>
      api.post<{ embedKey: EmbedKey; secret: string }>(path, {
        name,
        allowedOrigins: sites.split(/[\s,]+/).filter(Boolean),
      }),
    onSuccess: (result) => {
      client.invalidateQueries({ queryKey: ["embed-keys", orgId] });
      setCreated(result);
      setName("");
      setSites("");
    },
  });
  const revoke = useMutation({
    mutationFn: (id: string) => api.del(`${path}/${id}`),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["embed-keys", orgId] });
      toast("Embed key revoked");
    },
  });
  const err = create.error instanceof ApiError ? create.error : null;
  const active = (keys.data?.data ?? []).filter((k) => !k.revokedAt);
  const origin = window.location.origin;
  const kid = created?.embedKey.id ?? active[0]?.id ?? "<embed key id>";
  return (
    <>
      <Section
        title="Embed keys"
        description="Your backend signs a token with one of these for each of your users. Tokens last at most an hour and only reach the project and agent you put in them."
      >
        {keys.isPending ? (
          <SkeletonRows rows={2} />
        ) : keys.isError ? (
          <ErrorCallout error={keys.error} retry={() => keys.refetch()} />
        ) : active.length === 0 ? (
          <p className="faint">No embed keys yet.</p>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Key ID</th>
                  <th>Sites</th>
                  <th>Created</th>
                  <th>
                    <span className="visually-hidden">Action</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {active.map((k) => (
                  <tr key={k.id}>
                    <td>{k.name}</td>
                    <td className="data">{k.id}</td>
                    <td>
                      {k.allowedOrigins.length === 0 ? (
                        <span className="faint">Any site</span>
                      ) : (
                        k.allowedOrigins.join(", ")
                      )}
                    </td>
                    <td className="faint">{ago(k.createdAt)}</td>
                    <td className="num">
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost btn-danger"
                        disabled={revoke.isPending}
                        onClick={() => {
                          if (
                            window.confirm(
                              `Revoke ${k.name}? Embedded views signed with it stop loading.`,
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
        <form
          className="inline-form inline-form-start"
          onSubmit={(e) => {
            e.preventDefault();
            create.mutate();
          }}
        >
          <Field label="New embed key" error={err?.fieldError("name")}>
            {(p) => (
              <input
                {...p}
                className="input"
                placeholder="Production backend"
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
            )}
          </Field>
          <Field
            label="Sites allowed to show it"
            hint="Optional. Separate with spaces. Leave empty to allow any site."
            error={err?.fieldError("allowedOrigins")}
          >
            {(p) => (
              <input
                {...p}
                className="input"
                placeholder="https://seller.example.com"
                value={sites}
                onChange={(e) => setSites(e.target.value)}
              />
            )}
          </Field>
          <button
            type="submit"
            className="btn"
            data-loading={create.isPending}
            disabled={create.isPending || !name.trim()}
          >
            Create embed key
          </button>
        </form>
        {create.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={create.error} />
        ) : null}
      </Section>
      <Section
        title="Add it to your product"
        description="Sign on your server, render in your page. The token never carries more than the views and permissions you list."
      >
        <pre className="code">{`// Server (Node): sign a token for the signed-in user of your product
import { SignJWT } from "jose";

const token = await new SignJWT({
  org: "${orgId}",
  project: "${projectId}",
  target: agentId,            // or null for every agent in the project
  views: ["agent_quality", "run_diff", "trace"],
  permissions: ["read", "feedback"],
})
  .setProtectedHeader({ alg: "HS256", kid: "${kid}" })
  .setIssuer("${kid}")
  .setSubject(user.id)
  .setIssuedAt()
  .setExpirationTime("15m")
  .sign(new TextEncoder().encode(process.env.HYPERION_EMBED_SECRET));`}</pre>
        <pre className="code">{`<!-- Page -->
<script type="module" src="${origin}/embed/hyperion.js"></script>
<hyperion-agent-quality agent="support-bot" locale="id"></hyperion-agent-quality>
<hyperion-feedback trace="…"></hyperion-feedback>

<script type="module">
  // Fetch a fresh token from your server whenever the current one is about to expire.
  const tokenProvider = () => fetch("/api/hyperion-token").then((r) => r.text());
  for (const el of document.querySelectorAll("hyperion-agent-quality, hyperion-feedback")) {
    el.tokenProvider = tokenProvider;
    tokenProvider().then((token) => { el.token = token; });
  }
</script>`}</pre>
      </Section>
      {created ? (
        <OneTimeSecret
          title={`Embed key ${created.embedKey.name}`}
          secret={created.secret}
          onClose={() => setCreated(null)}
        >
          <p className="muted">
            Store it on your server as <code>HYPERION_EMBED_SECRET</code>. Never send it to a
            browser.
          </p>
        </OneTimeSecret>
      ) : null}
    </>
  );
}

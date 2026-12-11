import { type InfiniteData, useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { CopyValue } from "../../components/CopyValue";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { LoadMore } from "../../components/LoadMore";
import { OneTimeSecret } from "../../components/OneTimeSecret";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { ago } from "../../lib/format";
import { usePaged } from "../../lib/hooks";
import type {
  Page,
  ScimGroupMapping,
  ScimGroupRole,
  ScimToken,
  ScimTokenCreated,
} from "../../lib/types";
import { ROLE_CHOICES, roleSavedText } from "./scimRoles";

/** SCIM: the identity provider adds, removes and re-roles people without anyone touching Hyperion. */
export function Provisioning({ orgId }: { orgId: string }) {
  const baseUrl = `${window.location.origin}/scim/v2`;
  return (
    <Section
      title="Provisioning"
      description="With SCIM, your identity provider adds people when they are assigned the app, removes their access when they leave, and sets their role from their groups."
    >
      <div className="sso">
        <dl className="sso-facts">
          <div>
            <dt>SCIM base URL</dt>
            <dd>
              <CopyValue value={baseUrl} label="Copy the SCIM base URL" />
              <span className="field-hint">
                In Okta or Microsoft Entra ID, use this with a token below as an HTTP bearer header.
              </span>
            </dd>
          </div>
        </dl>
        <Tokens orgId={orgId} baseUrl={baseUrl} />
        <GroupRoles orgId={orgId} />
      </div>
    </Section>
  );
}

function Tokens({ orgId, baseUrl }: { orgId: string; baseUrl: string }) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/orgs/${orgId}/scim/tokens`;
  const key = ["scim-tokens", orgId];
  const [name, setName] = useState("");
  const [created, setCreated] = useState<ScimTokenCreated | null>(null);
  const tokens = usePaged<ScimToken>(key, path);
  const create = useMutation({
    mutationFn: () => api.post<ScimTokenCreated>(path, { name: name.trim() }),
    onSuccess: (result) => {
      client.invalidateQueries({ queryKey: key });
      setCreated(result);
      setName("");
    },
  });
  const revoke = useMutation({
    mutationFn: (id: string) => api.del(`${path}/${id}`),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: key });
      toast("Token revoked");
    },
  });
  const err = create.error instanceof ApiError ? create.error : null;
  const active = tokens.rows.filter((t) => !t.revokedAt);
  return (
    <div className="scim-block">
      <h3 className="form-title">Tokens</h3>
      {tokens.isPending ? (
        <SkeletonRows rows={2} />
      ) : tokens.isError ? (
        <ErrorCallout error={tokens.error} retry={() => tokens.refetch()} />
      ) : active.length === 0 ? (
        <p className="faint">No tokens. Create one for each provider that connects.</p>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Name</th>
                <th>Token</th>
                <th>Last used</th>
                <th>
                  <span className="visually-hidden">Action</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {active.map((t) => (
                <tr key={t.id}>
                  <td>{t.name}</td>
                  <td className="data">{t.prefix}…</td>
                  <td className="faint">{t.lastUsedAt ? ago(t.lastUsedAt) : "Never"}</td>
                  <td className="num">
                    <button
                      type="button"
                      className="btn btn-sm btn-ghost btn-danger"
                      disabled={revoke.isPending}
                      onClick={() => {
                        if (
                          window.confirm(
                            `Revoke ${t.name}? The provider using it can no longer add or remove anyone.`,
                          )
                        )
                          revoke.mutate(t.id);
                      }}
                    >
                      Revoke
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <LoadMore
            hasNext={tokens.hasNextPage}
            isLoading={tokens.isFetchingNextPage}
            onClick={() => tokens.fetchNextPage()}
          />
        </div>
      )}
      {revoke.error ? <ErrorCallout error={revoke.error} /> : null}
      <form
        className="scim-new-token"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        {create.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={create.error} />
        ) : null}
        <div className="scim-new-token-row">
          <Field label="New token for" error={err?.fieldError("name")}>
            {(p) => (
              <input
                {...p}
                className="input"
                placeholder="Okta production"
                value={name}
                onChange={(e) => setName(e.target.value)}
              />
            )}
          </Field>
          <button
            type="submit"
            className="btn"
            data-loading={create.isPending}
            disabled={create.isPending || !name.trim()}
          >
            Create token
          </button>
        </div>
        <p className="field-hint">
          Name it after the provider that will use it. While you rotate, keep both tokens, then
          revoke the old one.
        </p>
      </form>
      {created ? (
        <OneTimeSecret
          title={`SCIM token for ${created.scimToken.name}`}
          secret={created.token}
          onClose={() => setCreated(null)}
        >
          <p className="field-hint">
            In your provider, set the SCIM connector base URL to <code>{baseUrl}</code>, the unique
            identifier to <code>userName</code>, and authentication to HTTP header with this token.
          </p>
        </OneTimeSecret>
      ) : null}
    </div>
  );
}

function GroupRoles({ orgId }: { orgId: string }) {
  const client = useQueryClient();
  const toast = useToast();
  const key = ["scim-groups", orgId];
  const groups = usePaged<ScimGroupMapping>(key, `/v1/orgs/${orgId}/scim/groups`);
  const setRole = useMutation({
    mutationFn: ({ id, role }: { id: string; role: ScimGroupRole | null }) =>
      api.put<ScimGroupMapping>(`/v1/orgs/${orgId}/scim/groups/${id}`, { role }),
    onSuccess: (saved) => {
      client.setQueriesData<InfiniteData<Page<ScimGroupMapping>>>({ queryKey: key }, (old) =>
        old
          ? {
              ...old,
              pages: old.pages.map((page) => ({
                ...page,
                data: page.data.map((g) => (g.id === saved.id ? saved : g)),
              })),
            }
          : old,
      );
      toast(roleSavedText(saved.displayName, saved.role));
    },
  });
  return (
    <div className="scim-block">
      <h3 className="form-title">Groups and roles</h3>
      <p className="field-hint scim-rule">
        Someone in a group with a role gets the highest role among their groups, and only your
        identity provider changes it. Everyone else starts with the default role set under single
        sign-on, or as a member, and keeps whatever role you give them. Owners never change. Admins
        manage the organisation, members make changes, viewers only read.
      </p>
      {groups.isPending ? (
        <SkeletonRows rows={3} />
      ) : groups.isError ? (
        <ErrorCallout error={groups.error} retry={() => groups.refetch()} />
      ) : groups.rows.length === 0 ? (
        <p className="faint">
          No groups yet. They appear here once your provider pushes them: in Okta, under Push
          Groups; in Entra ID, by assigning groups to the app.
        </p>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Group</th>
                <th className="num">People</th>
                <th>Role</th>
              </tr>
            </thead>
            <tbody>
              {groups.rows.map((g) => (
                <tr key={g.id}>
                  <td>{g.displayName}</td>
                  <td className="num">{g.memberCount}</td>
                  <td>
                    <select
                      className="select select-sm"
                      aria-label={`Role for ${g.displayName}`}
                      value={g.role ?? ""}
                      disabled={setRole.isPending && setRole.variables?.id === g.id}
                      onChange={(e) =>
                        setRole.mutate({
                          id: g.id,
                          role: (e.target.value || null) as ScimGroupRole | null,
                        })
                      }
                    >
                      {ROLE_CHOICES.map((c) => (
                        <option key={c.value} value={c.value}>
                          {c.label}
                        </option>
                      ))}
                    </select>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <LoadMore
            hasNext={groups.hasNextPage}
            isLoading={groups.isFetchingNextPage}
            onClick={() => groups.fetchNextPage()}
          />
        </div>
      )}
      {setRole.error ? <ErrorCallout error={setRole.error} /> : null}
    </div>
  );
}

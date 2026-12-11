import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { CopyValue } from "../../components/CopyValue";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { Mark } from "../../components/Mark";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { SsoConnection, SsoConnectionInput, SsoDefaultRole } from "../../lib/types";

const ssoKey = (orgId: string) => ["sso", orgId];

/** The org's OpenID Connect connection: what an owner or admin sets up once per organisation. */
export function SingleSignOn({ orgId, orgName }: { orgId: string; orgName: string }) {
  const connection = useQuery({
    queryKey: ssoKey(orgId),
    // No connection yet is a 404, which this screen reads as "set one up", not as an error.
    queryFn: () =>
      api
        .get<SsoConnection>(`/v1/orgs/${orgId}/sso`)
        .catch((error) =>
          error instanceof ApiError && error.status === 404 ? null : Promise.reject(error),
        ),
  });
  if (connection.isPending) return <SkeletonRows rows={6} />;
  if (connection.isError)
    return <ErrorCallout error={connection.error} retry={() => connection.refetch()} />;
  const current = connection.data;
  return (
    <div className="sso">
      <p className="sso-lede">
        People in {orgName} sign in through your identity provider: Okta, Microsoft Entra ID, Google
        Workspace, Keycloak or any other OpenID Connect provider. The first sign-in adds them to the
        organisation; nobody needs an invitation.
      </p>
      {current ? <ConnectionStatus connection={current} /> : null}
      {/* Remount after a save so the form starts from what the server stored. */}
      <ConnectionForm key={current?.updatedAt ?? "new"} orgId={orgId} current={current} />
    </div>
  );
}

function ConnectionStatus({ connection }: { connection: SsoConnection }) {
  return (
    <dl className="sso-facts">
      <div>
        <dt>Status</dt>
        <dd>
          <span className="sso-status">
            {connection.isEnabled ? <Mark tone="pass">On</Mark> : <Mark tone="idle">Off</Mark>}
            {connection.isEnabled
              ? connection.isRequired
                ? "Members must sign in through the provider."
                : "Members can use the provider or a password."
              : "Nobody can sign in through the provider yet."}
          </span>
        </dd>
      </div>
      <div>
        <dt>Callback URL</dt>
        <dd>
          {connection.redirectUri ? (
            <>
              <CopyValue value={connection.redirectUri} label="Copy the callback URL" />
              <span className="field-hint">
                Register this as the redirect URI of the application at your provider.
              </span>
            </>
          ) : (
            <span className="field-hint">
              The server has no public URL. Set <code>HYPERION_PUBLIC_URL</code> so the provider can
              send people back.
            </span>
          )}
        </dd>
      </div>
      <div>
        <dt>Sign-in link</dt>
        <dd>
          <CopyValue value={connection.signInUrl} label="Copy the sign-in link" />
          <span className="field-hint">
            Share it with your team: it goes straight to your provider and back here.
          </span>
        </dd>
      </div>
    </dl>
  );
}

function ConnectionForm({ orgId, current }: { orgId: string; current: SsoConnection | null }) {
  const client = useQueryClient();
  const toast = useToast();
  const [issuer, setIssuer] = useState(current?.issuer ?? "");
  const [clientId, setClientId] = useState(current?.clientId ?? "");
  const [clientSecret, setClientSecret] = useState("");
  const [defaultRole, setDefaultRole] = useState<SsoDefaultRole>(current?.defaultRole ?? "member");
  // A new connection starts off: the callback URL only appears after the first save, and the
  // provider must know it before anyone can sign in.
  const [isEnabled, setIsEnabled] = useState(current?.isEnabled ?? false);
  const [isRequired, setIsRequired] = useState(current?.isRequired ?? false);

  const save = useMutation({
    mutationFn: () => {
      const body: SsoConnectionInput = {
        issuer: issuer.trim(),
        clientId: clientId.trim(),
        defaultRole,
        isEnabled,
        // Requiring a provider nobody can use would lock members out.
        isRequired: isEnabled && isRequired,
        ...(clientSecret ? { clientSecret } : {}),
      };
      return api.put<SsoConnection>(`/v1/orgs/${orgId}/sso`, body);
    },
    onSuccess: (saved) => {
      client.setQueryData(ssoKey(orgId), saved);
      toast(current ? "Single sign-on saved" : "Single sign-on set up");
    },
  });
  const remove = useMutation({
    mutationFn: () => api.del(`/v1/orgs/${orgId}/sso`),
    onSuccess: () => {
      client.setQueryData(ssoKey(orgId), null);
      toast("Single sign-on removed");
    },
  });

  const err = save.error instanceof ApiError ? save.error : null;
  const inline = ["issuer", "clientId", "clientSecret", "defaultRole"];
  const isInlineOnly =
    err !== null &&
    err.fieldErrors.length > 0 &&
    err.fieldErrors.every((e) => inline.includes(e.field.replace(/^\//, "")));
  const canSave =
    issuer.trim() !== "" && clientId.trim() !== "" && (current !== null || clientSecret !== "");

  return (
    <form
      className="form-grid form-narrow"
      onSubmit={(e) => {
        e.preventDefault();
        save.mutate();
      }}
      noValidate
    >
      {save.error && !isInlineOnly ? <ErrorCallout error={save.error} /> : null}
      {remove.error ? <ErrorCallout error={remove.error} /> : null}
      <Field
        label="Issuer URL"
        hint="The provider's base URL, such as https://accounts.google.com. It must serve /.well-known/openid-configuration."
        error={err?.fieldError("issuer")}
      >
        {(p) => (
          <input
            {...p}
            className="input"
            type="url"
            inputMode="url"
            autoComplete="off"
            spellCheck={false}
            placeholder="https://login.example.com"
            value={issuer}
            onChange={(e) => setIssuer(e.target.value)}
          />
        )}
      </Field>
      <div className="form-row">
        <Field label="Client ID" error={err?.fieldError("clientId")}>
          {(p) => (
            <input
              {...p}
              className="input"
              autoComplete="off"
              spellCheck={false}
              value={clientId}
              onChange={(e) => setClientId(e.target.value)}
            />
          )}
        </Field>
        <Field
          label="Client secret"
          hint={current ? "Stored encrypted. Leave empty to keep it." : undefined}
          error={err?.fieldError("clientSecret")}
        >
          {(p) => (
            <input
              {...p}
              className="input"
              type="password"
              autoComplete="new-password"
              placeholder={current ? "Unchanged" : ""}
              value={clientSecret}
              onChange={(e) => setClientSecret(e.target.value)}
            />
          )}
        </Field>
      </div>
      <Field
        label="Role on first sign-in"
        hint="It also applies to people your identity provider adds. You can change a role later under Members, unless a provisioning group sets it."
        error={err?.fieldError("defaultRole")}
      >
        {(p) => (
          <select
            {...p}
            className="select"
            value={defaultRole}
            onChange={(e) => setDefaultRole(e.target.value as SsoDefaultRole)}
          >
            <option value="member">Member: can make changes</option>
            <option value="viewer">Viewer: can only read</option>
          </select>
        )}
      </Field>
      <fieldset className="fieldset">
        <legend className="field-label">Sign-in</legend>
        <label className="checkbox">
          <input
            type="checkbox"
            checked={isEnabled}
            onChange={(e) => setIsEnabled(e.target.checked)}
          />
          Let people sign in through this provider
        </label>
        {current === null ? (
          <p className="field-hint">
            Save first to get the callback URL, register it at your provider, then turn this on.
          </p>
        ) : null}
        <label className="checkbox">
          <input
            type="checkbox"
            checked={isRequired}
            disabled={!isEnabled}
            onChange={(e) => setIsRequired(e.target.checked)}
          />
          Require it for everyone but owners
        </label>
        <p className="field-hint">
          Members and viewers can no longer use a password. Owners still can, so a provider outage
          never locks the organisation out.
        </p>
      </fieldset>
      <div className="form-actions sso-actions">
        <button
          type="submit"
          className="btn btn-primary"
          data-loading={save.isPending}
          disabled={save.isPending || !canSave}
        >
          {current ? "Save single sign-on" : "Set up single sign-on"}
        </button>
        {current ? (
          <button
            type="button"
            className="btn btn-ghost"
            data-loading={remove.isPending}
            disabled={remove.isPending}
            onClick={() => {
              if (
                window.confirm(
                  "Remove single sign-on? People who only sign in through the provider lose access until it is set up again.",
                )
              )
                remove.mutate();
            }}
          >
            Remove single sign-on
          </button>
        ) : null}
      </div>
    </form>
  );
}

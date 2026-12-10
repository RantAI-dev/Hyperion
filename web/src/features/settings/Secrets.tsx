import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { ago } from "../../lib/format";
import type { SecretName } from "../../lib/types";

/** Write-only values (model API keys, agent tokens). Agents reference them as {{ secrets.NAME }}. */
export function Secrets({ projectId }: { projectId: string }) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/projects/${projectId}/secrets`;
  const [name, setName] = useState("");
  const [value, setValue] = useState("");
  const secrets = useQuery({
    queryKey: ["secrets", projectId],
    queryFn: () => api.get<{ data: SecretName[] }>(path),
  });
  const save = useMutation({
    mutationFn: () => api.put(`${path}/${encodeURIComponent(name)}`, { value }),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["secrets", projectId] });
      toast(`Secret ${name} saved`);
      setName("");
      setValue("");
    },
  });
  const remove = useMutation({
    mutationFn: (n: string) => api.del(`${path}/${encodeURIComponent(n)}`),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["secrets", projectId] });
      toast("Secret deleted");
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;
  const isValidName = /^[A-Z][A-Z0-9_]*$/.test(name);
  return (
    <>
      <Section
        title="Secrets"
        description={
          <>
            Encrypted at rest and never shown again. Use one in an agent's connection as{" "}
            <code>{"{{ secrets.NAME }}"}</code>.
          </>
        }
      >
        {secrets.isPending ? (
          <SkeletonRows rows={3} />
        ) : secrets.isError ? (
          <ErrorCallout error={secrets.error} retry={() => secrets.refetch()} />
        ) : secrets.data.data.length === 0 ? (
          <p className="faint">
            No secrets yet. Add the API key of the model your agent or judge calls.
          </p>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Updated</th>
                  <th>
                    <span className="visually-hidden">Action</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {secrets.data.data.map((s) => (
                  <tr key={s.name}>
                    <td className="data">{s.name}</td>
                    <td className="faint">{ago(s.updatedAt)}</td>
                    <td className="num">
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        onClick={() => setName(s.name)}
                      >
                        Replace
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost btn-danger"
                        disabled={remove.isPending}
                        onClick={() => {
                          if (window.confirm(`Delete ${s.name}? Agents that use it stop working.`))
                            remove.mutate(s.name);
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
        autoComplete="off"
        onSubmit={(e) => {
          e.preventDefault();
          save.mutate();
        }}
      >
        <h3 className="form-title">Add or replace a secret</h3>
        {save.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={save.error} />
        ) : null}
        <div className="form-row">
          <Field
            label="Name"
            hint="Capital letters, digits and underscores."
            error={
              name && !isValidName
                ? "Use capital letters, digits and underscores, starting with a letter."
                : err?.fieldError("name")
            }
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                placeholder="OPENAI_API_KEY"
                value={name}
                onChange={(e) => setName(e.target.value.toUpperCase())}
              />
            )}
          </Field>
          <Field label="Value" error={err?.fieldError("value")}>
            {(p) => (
              <input
                {...p}
                className="input data"
                type="password"
                autoComplete="new-password"
                value={value}
                onChange={(e) => setValue(e.target.value)}
              />
            )}
          </Field>
        </div>
        <div className="form-actions">
          <button
            type="submit"
            className="btn btn-primary"
            data-loading={save.isPending}
            disabled={save.isPending || !isValidName || !value}
          >
            Save secret
          </button>
        </div>
      </form>
    </>
  );
}

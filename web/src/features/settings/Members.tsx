import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { Mark } from "../../components/Mark";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { Member, Role } from "../../lib/types";

const ROLES: [Role, string][] = [
  ["owner", "Owner"],
  ["admin", "Admin"],
  ["member", "Member"],
  ["viewer", "Viewer"],
];

export function Members({
  orgId,
  myUserId,
  canManage,
}: {
  orgId: string;
  myUserId: string;
  canManage: boolean;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/orgs/${orgId}/members`;
  const [email, setEmail] = useState("");
  const [role, setRole] = useState<Role>("member");
  const members = useQuery({
    queryKey: ["members", orgId],
    queryFn: () => api.get<{ data: Member[] }>(path),
  });
  const refresh = () => client.invalidateQueries({ queryKey: ["members", orgId] });
  const add = useMutation({
    mutationFn: () => api.post<Member>(path, { email, role }),
    onSuccess: () => {
      refresh();
      toast(`${email} added`);
      setEmail("");
    },
  });
  const change = useMutation({
    mutationFn: ({ userId, role: r }: { userId: string; role: Role }) =>
      api.patch(`${path}/${userId}`, { role: r }),
    onSuccess: () => {
      refresh();
      toast("Role changed");
    },
  });
  const remove = useMutation({
    mutationFn: (userId: string) => api.del(`${path}/${userId}`),
    onSuccess: () => {
      refresh();
      toast("Member removed");
    },
  });
  const addErr = add.error instanceof ApiError ? add.error : null;
  return (
    <>
      <Section
        title="Members"
        description="Everyone in this organisation sees every project in it. Viewers can read; members can run suites and edit cases; admins manage keys and secrets."
      >
        {members.isPending ? (
          <SkeletonRows rows={3} />
        ) : members.isError ? (
          <ErrorCallout error={members.error} retry={() => members.refetch()} />
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Name</th>
                  <th>Email</th>
                  <th>Role</th>
                  <th>
                    <span className="visually-hidden">Action</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {members.data.data.map((m) => (
                  <tr key={m.userId} data-muted={m.isSuspended || undefined}>
                    <td>
                      {m.name}
                      {m.userId === myUserId ? <span className="faint"> (you)</span> : null}
                      {m.isSuspended ? (
                        <span className="member-state">
                          <Mark tone="idle">Suspended by your identity provider</Mark>
                        </span>
                      ) : null}
                    </td>
                    <td className="data">{m.email}</td>
                    <td>
                      {m.isRoleFromGroups ? (
                        <span className="member-role">
                          {ROLES.find(([id]) => id === m.role)?.[1]}
                          <span className="field-hint">From identity provider groups</span>
                        </span>
                      ) : canManage ? (
                        <select
                          className="select select-sm"
                          aria-label={`Role of ${m.name}`}
                          value={m.role}
                          disabled={change.isPending}
                          onChange={(e) =>
                            change.mutate({ userId: m.userId, role: e.target.value as Role })
                          }
                        >
                          {ROLES.map(([id, label]) => (
                            <option key={id} value={id}>
                              {label}
                            </option>
                          ))}
                        </select>
                      ) : (
                        ROLES.find(([id]) => id === m.role)?.[1]
                      )}
                    </td>
                    <td className="num">
                      {canManage && m.userId !== myUserId ? (
                        <button
                          type="button"
                          className="btn btn-sm btn-ghost btn-danger"
                          disabled={remove.isPending}
                          onClick={() => {
                            if (window.confirm(`Remove ${m.name} from this organisation?`))
                              remove.mutate(m.userId);
                          }}
                        >
                          Remove
                        </button>
                      ) : null}
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
        {change.error ? <ErrorCallout error={change.error} /> : null}
        {remove.error ? <ErrorCallout error={remove.error} /> : null}
      </Section>
      {canManage ? (
        <form
          className="form-grid form-narrow"
          onSubmit={(e) => {
            e.preventDefault();
            add.mutate();
          }}
        >
          <h3 className="form-title">Add a member</h3>
          {add.error && !(addErr && (addErr.fieldErrors.length > 0 || addErr.is("not_found"))) ? (
            <ErrorCallout error={add.error} />
          ) : null}
          <div className="form-row">
            <Field
              label="Email"
              hint="They need a Hyperion account on this instance first."
              error={
                addErr?.is("not_found")
                  ? "No account uses this email. Ask them to sign up, then add them."
                  : addErr?.fieldError("email")
              }
            >
              {(p) => (
                <input
                  {...p}
                  className="input"
                  type="email"
                  autoComplete="off"
                  value={email}
                  onChange={(e) => setEmail(e.target.value)}
                />
              )}
            </Field>
            <Field label="Role">
              {(p) => (
                <select
                  {...p}
                  className="select"
                  value={role}
                  onChange={(e) => setRole(e.target.value as Role)}
                >
                  {ROLES.map(([id, label]) => (
                    <option key={id} value={id}>
                      {label}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </div>
          <div className="form-actions">
            <button
              type="submit"
              className="btn btn-primary"
              data-loading={add.isPending}
              disabled={add.isPending || !email.includes("@")}
            >
              Add member
            </button>
          </div>
        </form>
      ) : null}
    </>
  );
}

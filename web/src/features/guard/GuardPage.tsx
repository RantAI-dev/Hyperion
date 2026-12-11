import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { PageHead, Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { api } from "../../lib/api";
import { ago } from "../../lib/format";
import { usePaged, useProjectId } from "../../lib/hooks";
import type { GuardPolicy } from "../../lib/types";
import { describeAssertion } from "../suites";
import { GuardTester } from "./GuardTester";
import { PolicyDialog } from "./PolicyDialog";
import { redactPhrase, STAGE_SHORT } from "./policyText";

export function GuardPage() {
  const projectId = useProjectId();
  const client = useQueryClient();
  const toast = useToast();
  const [editing, setEditing] = useState<GuardPolicy | "new" | null>(null);
  useTopbar([{ label: "Guard" }]);
  const path = `/v1/projects/${projectId}/guard-policies`;
  const policies = usePaged<GuardPolicy>(["guard-policies", projectId], path);
  const toggle = useMutation({
    mutationFn: (p: GuardPolicy) => api.patch(`${path}/${p.id}`, { isEnabled: !p.isEnabled }),
    onSuccess: (_, p) => {
      client.invalidateQueries({ queryKey: ["guard-policies", projectId] });
      toast(p.isEnabled ? `${p.name} paused` : `${p.name} resumed`);
    },
  });
  const newButton = (
    <button type="button" className="btn btn-primary" onClick={() => setEditing("new")}>
      New policy
    </button>
  );
  const list = policies.rows;
  return (
    <>
      <PageHead
        title="Guard"
        description="Checks your product runs on the live path: on a user's message before your agent sees it, or on your agent's answer before the user does. Your code calls a policy by its key, so changing a check here needs no deploy."
        actions={list.length > 0 ? newButton : undefined}
      />
      {policies.isPending ? (
        <SkeletonRows rows={4} />
      ) : policies.isError ? (
        <ErrorCallout error={policies.error} retry={() => policies.refetch()} />
      ) : list.length === 0 ? (
        <Empty title="No guard policies yet" action={newButton}>
          A policy is a few fast checks behind one key, for example "support-input": block prompt
          injection in English, Indonesian and Malay, and redact NIK and phone numbers before the
          message reaches your model.
        </Empty>
      ) : (
        <>
          <Section title="Policies">
            <div className="table-wrap">
              <table className="table guard-policies">
                <thead>
                  <tr>
                    <th>Policy</th>
                    <th>Runs</th>
                    <th>Checks</th>
                    <th>If a check fails</th>
                    <th>Redacts</th>
                    <th>Changed</th>
                    <th>
                      <span className="visually-hidden">Actions</span>
                    </th>
                  </tr>
                </thead>
                <tbody>
                  {list.map((p) => (
                    <tr key={p.id} data-muted={p.isEnabled ? undefined : true}>
                      <td>
                        <button type="button" className="row-link" onClick={() => setEditing(p)}>
                          {p.name}
                        </button>
                        <div className="faint data">{p.key}</div>
                      </td>
                      <td>{STAGE_SHORT[p.stage]}</td>
                      <td>
                        <ChecksSummary policy={p} />
                      </td>
                      <td>{p.onFail === "block" ? "Block" : "Flag"}</td>
                      <td className="faint">{redactPhrase(p.redactKinds)}</td>
                      <td className="faint">{ago(p.updatedAt)}</td>
                      <td className="num">
                        <button
                          type="button"
                          className="btn btn-sm btn-ghost"
                          disabled={toggle.isPending}
                          onClick={() => toggle.mutate(p)}
                        >
                          {p.isEnabled ? "Pause" : "Resume"}
                        </button>
                      </td>
                    </tr>
                  ))}
                </tbody>
              </table>
              <LoadMore
                hasNext={policies.hasNextPage}
                isLoading={policies.isFetchingNextPage}
                onClick={() => policies.fetchNextPage()}
              />
            </div>
            {toggle.error ? <ErrorCallout error={toggle.error} /> : null}
          </Section>
          <Section
            title="Try a policy"
            description="Runs the live policy on text you paste, through the same route your product calls. Nothing is stored."
          >
            <GuardTester projectId={projectId} policies={list} />
          </Section>
        </>
      )}
      {editing ? (
        <PolicyDialog
          projectId={projectId}
          existing={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
        />
      ) : null}
    </>
  );
}

function ChecksSummary({ policy }: { policy: GuardPolicy }) {
  const [first, ...rest] = policy.checks;
  if (!first) return <span className="faint">None</span>;
  return (
    <span>
      {describeAssertion(first)}
      {rest.length > 0 ? <span className="faint"> and {rest.length} more</span> : null}
    </span>
  );
}

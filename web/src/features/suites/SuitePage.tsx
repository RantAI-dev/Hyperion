import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useParams } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows, Warning } from "../../components/Feedback";
import { Mark } from "../../components/Mark";
import { PageHead, Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { api } from "../../lib/api";
import { ago, truncate } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { Case, CaseOrigin, ResolvedSuite, SuiteDetail } from "../../lib/types";
import { describeAssertion } from "./AssertionEditor";
import { CaseDialog } from "./CaseDialog";
import { RunSuiteDialog } from "./RunSuiteDialog";
import { SuiteSettings } from "./SuiteSettings";
import { LEVEL_LABEL } from "./SuitesPage";

type Tab = "cases" | "inherited" | "source" | "settings";

export function SuitePage() {
  const projectId = useProjectId();
  const { suiteId } = useParams({ strict: false }) as { suiteId: string };
  const base = `/p/${projectId}`;
  const [tab, setTab] = useState<Tab>("cases");
  const [editing, setEditing] = useState<Case | "new" | null>(null);
  const [isRunning, setRunning] = useState(false);
  const suite = useQuery({
    queryKey: ["suite", suiteId],
    queryFn: () => api.get<SuiteDetail>(`/v1/projects/${projectId}/suites/${suiteId}`),
  });
  useTopbar([{ label: "Suites", to: `${base}/suites` }, { label: suite.data?.name ?? "Suite" }]);

  if (suite.isPending) return <SkeletonRows rows={8} />;
  if (suite.isError) return <ErrorCallout error={suite.error} retry={() => suite.refetch()} />;
  const s = suite.data;
  const isEditable = s.level !== "platform";
  const hasParent = s.parentChain.length > 0;
  const tabs: [Tab, string][] = [
    ["cases", `Cases (${s.cases.length})`],
    ...(hasParent ? ([["inherited", "Inherited"]] as [Tab, string][]) : []),
    ["source", "YAML"],
    ...(isEditable ? ([["settings", "Settings"]] as [Tab, string][]) : []),
  ];

  return (
    <>
      <PageHead
        title={s.name}
        description={
          <>
            {LEVEL_LABEL[s.level]} suite <span className="data">{s.key}</span>, revision{" "}
            {s.revision}
            {hasParent ? (
              <>
                , extends{" "}
                {s.parentChain.map((p, i) => (
                  <span key={p.id}>
                    {i > 0 ? " → " : null}
                    <Link to={`${base}/suites/${p.id}`}>{p.name}</Link>
                  </span>
                ))}
              </>
            ) : null}
          </>
        }
        actions={
          <>
            {isEditable ? (
              <button type="button" className="btn" onClick={() => setEditing("new")}>
                Add case
              </button>
            ) : null}
            <button type="button" className="btn btn-primary" onClick={() => setRunning(true)}>
              Run suite
            </button>
          </>
        }
      />
      {s.source === "code" && isEditable ? (
        <Warning>
          This suite is pushed from a repository. Edits made here are replaced the next time someone
          runs <code>hyperion suite push</code>; change the YAML file instead.
        </Warning>
      ) : null}
      <div className="tabs" role="tablist">
        {tabs.map(([id, label]) => (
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
      {tab === "cases" ? <CasesTable suite={s} onEdit={isEditable ? setEditing : null} /> : null}
      {tab === "inherited" ? <InheritedCases projectId={projectId} suite={s} /> : null}
      {tab === "source" ? <SourceTab projectId={projectId} suite={s} /> : null}
      {tab === "settings" ? <SuiteSettings projectId={projectId} suite={s} /> : null}
      {editing ? (
        <CaseDialog
          projectId={projectId}
          suiteId={s.id}
          existing={editing === "new" ? null : editing}
          canRequire={s.level !== "agent"}
          onClose={() => setEditing(null)}
        />
      ) : null}
      {isRunning ? (
        <RunSuiteDialog projectId={projectId} suite={s} onClose={() => setRunning(false)} />
      ) : null}
    </>
  );
}

function inputPreview(c: Case): string {
  const input = c.spec.input;
  if (typeof input === "string") return truncate(input, 90);
  const lastUser = [...input].reverse().find((m) => m.role === "user");
  return `${input.length} messages, last: ${truncate(lastUser?.content ?? "", 60)}`;
}

function CasesTable({
  suite,
  onEdit,
}: {
  suite: SuiteDetail;
  onEdit: ((c: Case | "new") => void) | null;
}) {
  const projectId = useProjectId();
  const cases = suite.cases.filter((c) => !c.isArchived);
  if (cases.length === 0) {
    return (
      <Empty
        title="No cases in this suite"
        action={
          onEdit ? (
            <button type="button" className="btn btn-primary" onClick={() => onEdit("new")}>
              Add case
            </button>
          ) : null
        }
      >
        A case is one input and the checks its answer must pass. Turn a bad production answer into a
        case from its trace.
      </Empty>
    );
  }
  return (
    <div className="table-wrap">
      <table className="table">
        <thead>
          <tr>
            <th>Case</th>
            <th>Input</th>
            <th>Checks</th>
            <th>Policy</th>
          </tr>
        </thead>
        <tbody>
          {cases.map((c) => {
            const checks = c.spec.assert ?? [];
            return (
              <tr
                key={c.id}
                data-href={onEdit ? true : undefined}
                onClick={onEdit ? () => onEdit(c) : undefined}
              >
                <td>
                  {onEdit ? (
                    <button type="button" className="row-link data" onClick={() => onEdit(c)}>
                      {c.key}
                    </button>
                  ) : (
                    <span className="data">{c.key}</span>
                  )}
                  {c.spec.description ? <div className="faint">{c.spec.description}</div> : null}
                  {c.sourceTraceId ? (
                    <div>
                      <Link
                        to={`/p/${projectId}/traces/${c.sourceTraceId}`}
                        className="faint"
                        onClick={(e) => e.stopPropagation()}
                      >
                        From a production trace
                      </Link>
                    </div>
                  ) : null}
                </td>
                <td className="muted">{inputPreview(c)}</td>
                <td>
                  {checks.length === 0 ? (
                    <span className="faint">None</span>
                  ) : (
                    <ul className="plain-list">
                      {checks.slice(0, 3).map((a, i) => (
                        // biome-ignore lint/suspicious/noArrayIndexKey: assertion order is its identity.
                        <li key={i}>{truncate(describeAssertion(a), 70)}</li>
                      ))}
                      {checks.length > 3 ? (
                        <li className="faint">and {checks.length - 3} more</li>
                      ) : null}
                    </ul>
                  )}
                </td>
                <td>
                  {c.policy === "required" ? (
                    <Mark tone="warn">Required</Mark>
                  ) : (
                    <span className="faint">Default</span>
                  )}
                </td>
              </tr>
            );
          })}
        </tbody>
      </table>
    </div>
  );
}

function InheritedCases({ projectId, suite }: { projectId: string; suite: SuiteDetail }) {
  const client = useQueryClient();
  const toast = useToast();
  const [skipping, setSkipping] = useState<CaseOrigin | null>(null);
  const [reason, setReason] = useState("");
  const resolved = useQuery({
    queryKey: ["suite-resolved", suite.id],
    queryFn: () => api.get<ResolvedSuite>(`/v1/projects/${projectId}/suites/${suite.id}/resolved`),
  });
  const optOut = useMutation({
    mutationFn: (o: CaseOrigin) =>
      api.post(`/v1/projects/${projectId}/suites/${suite.id}/opt-outs`, {
        caseId: o.caseId,
        reason,
      }),
    onSuccess: () => {
      client.invalidateQueries({ queryKey: ["suite-resolved", suite.id] });
      toast("Case skipped for this suite");
      setSkipping(null);
      setReason("");
    },
  });
  if (resolved.isPending) return <SkeletonRows rows={6} />;
  if (resolved.isError)
    return <ErrorCallout error={resolved.error} retry={() => resolved.refetch()} />;
  const inherited = resolved.data.origins.filter((o) => o.suiteId !== suite.id);
  if (inherited.length === 0)
    return <Empty title="Nothing inherited">The suites this one extends have no cases yet.</Empty>;
  return (
    <Section
      title="Cases from broader suites"
      description="These run with every run of this suite. Required cases always run; a default case can be skipped here with a reason, which is kept in the audit log."
    >
      {optOut.error ? <ErrorCallout error={optOut.error} /> : null}
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>Case</th>
              <th>From</th>
              <th>Policy</th>
              <th>
                <span className="visually-hidden">Action</span>
              </th>
            </tr>
          </thead>
          <tbody>
            {inherited.map((o) => (
              <tr key={o.caseId} data-muted={o.isOptedOut || undefined}>
                <td className="data">{o.caseKey}</td>
                <td>
                  {o.suiteName} <span className="faint">({LEVEL_LABEL[o.level]})</span>
                </td>
                <td>
                  {o.policy === "required" ? (
                    <Mark tone="warn">Required</Mark>
                  ) : o.isOptedOut ? (
                    <span className="faint" title={o.optOutReason ?? undefined}>
                      Skipped: {o.optOutReason}
                    </span>
                  ) : (
                    <span className="faint">Default</span>
                  )}
                </td>
                <td className="num">
                  {o.policy === "default" && !o.isOptedOut ? (
                    skipping?.caseId === o.caseId ? (
                      <form
                        className="inline-form"
                        onSubmit={(e) => {
                          e.preventDefault();
                          optOut.mutate(o);
                        }}
                      >
                        <input
                          className="input input-sm"
                          aria-label={`Why skip ${o.caseKey}`}
                          placeholder="Why this agent skips it"
                          value={reason}
                          // biome-ignore lint/a11y/noAutofocus: the field appears because the person just asked for it.
                          autoFocus
                          onChange={(e) => setReason(e.target.value)}
                        />
                        <button
                          type="submit"
                          className="btn btn-sm"
                          disabled={!reason.trim() || optOut.isPending}
                          data-loading={optOut.isPending}
                        >
                          Skip
                        </button>
                        <button
                          type="button"
                          className="btn btn-sm btn-ghost"
                          onClick={() => setSkipping(null)}
                        >
                          Cancel
                        </button>
                      </form>
                    ) : (
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        onClick={() => setSkipping(o)}
                      >
                        Skip here
                      </button>
                    )
                  ) : null}
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </Section>
  );
}

function SourceTab({ projectId, suite }: { projectId: string; suite: SuiteDetail }) {
  const toast = useToast();
  const source = useQuery({
    queryKey: ["suite-source", suite.id, suite.revision],
    queryFn: () => api.get<string>(`/v1/projects/${projectId}/suites/${suite.id}/source`),
  });
  const file = `hyperion/${suite.key}.suite.yaml`;
  return (
    <Section
      title="Suite as code"
      description={
        <>
          Save this as <code>{file}</code> in your repository.{" "}
          <code>hyperion suite push {file}</code> updates this suite;{" "}
          <code>hyperion eval run {file} --gate</code> runs it in CI. Last changed{" "}
          {ago(suite.updatedAt)}.
        </>
      }
      actions={
        source.data ? (
          <button
            type="button"
            className="btn btn-sm"
            onClick={() =>
              navigator.clipboard.writeText(source.data).then(
                () => toast("YAML copied"),
                () => toast("Copy failed. Select the text and copy it instead.", "error"),
              )
            }
          >
            Copy YAML
          </button>
        ) : null
      }
    >
      {source.isPending ? (
        <SkeletonRows rows={10} />
      ) : source.isError ? (
        <ErrorCallout error={source.error} retry={() => source.refetch()} />
      ) : (
        <pre className="code code-full">{source.data}</pre>
      )}
    </Section>
  );
}

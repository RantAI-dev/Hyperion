import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { Mark } from "../../components/Mark";
import { PageHead, Section } from "../../components/Page";
import { Tabs } from "../../components/Tabs";
import { useToast } from "../../components/Toast";
import { api } from "../../lib/api";
import { ago, span, when } from "../../lib/format";
import { usePaged, useProjectId } from "../../lib/hooks";
import { useMe, useProject } from "../../lib/session";
import type { Alert, Slo } from "../../lib/types";
import { AlertChannels } from "./AlertChannels";
import { indicatorOf, indicatorValue } from "./indicators";
import { Scoring } from "./Scoring";
import { SloDialog } from "./SloDialog";
import { Webhooks } from "./Webhooks";

const TABS = [
  ["slos", "Objectives"],
  ["scoring", "Scoring"],
  ["alerts", "Alerts"],
  ["channels", "Slack and PagerDuty"],
  ["webhooks", "Webhooks"],
] as const;
type Tab = (typeof TABS)[number][0];

export function MonitorsPage() {
  const projectId = useProjectId();
  // The tab lives in the URL so a link (or the back button) lands on the same tab.
  const search = useSearch({ strict: false }) as { tab?: string };
  const navigate = useNavigate();
  const tab: Tab = TABS.find(([id]) => id === search.tab)?.[0] ?? "slos";
  const setTab = (next: Tab) =>
    navigate({ to: ".", search: next === "slos" ? {} : { tab: next }, replace: true });
  useTopbar([{ label: "Monitors" }]);
  return (
    <>
      <PageHead
        title="Monitors"
        description="Objectives and scoring on production traffic. When an objective is missed for its window, an alert fires and goes to every Slack channel, PagerDuty service and webhook subscribed to it."
      />
      <Tabs label="Monitors" tabs={TABS} value={tab} onChange={setTab} />
      {tab === "slos" ? <Slos projectId={projectId} /> : null}
      {tab === "scoring" ? <Scoring projectId={projectId} /> : null}
      {tab === "alerts" ? <Alerts projectId={projectId} /> : null}
      {tab === "channels" ? <Channels projectId={projectId} /> : null}
      {tab === "webhooks" ? <Webhooks projectId={projectId} /> : null}
    </>
  );
}

const STATE: Record<Slo["state"], { tone: "pass" | "fail" | "idle"; label: string }> = {
  ok: { tone: "pass", label: "Met" },
  breached: { tone: "fail", label: "Missed" },
  no_data: { tone: "idle", label: "No data" },
};

function Slos({ projectId }: { projectId: string }) {
  const client = useQueryClient();
  const toast = useToast();
  const [editing, setEditing] = useState<Slo | "new" | null>(null);
  const path = `/v1/projects/${projectId}/slos`;
  const slos = usePaged<Slo>(["slos", projectId], path, {}, { refetchInterval: 60_000 });
  const toggle = useMutation({
    mutationFn: (s: Slo) => api.patch(`${path}/${s.id}`, { isEnabled: !s.isEnabled }),
    onSuccess: (_, s) => {
      client.invalidateQueries({ queryKey: ["slos", projectId] });
      toast(s.isEnabled ? "Objective paused" : "Objective resumed");
    },
  });
  const newButton = (
    <button type="button" className="btn btn-primary" onClick={() => setEditing("new")}>
      New objective
    </button>
  );
  return (
    <>
      {slos.isPending ? (
        <SkeletonRows rows={4} />
      ) : slos.isError ? (
        <ErrorCallout error={slos.error} retry={() => slos.refetch()} />
      ) : slos.rows.length === 0 ? (
        <Empty title="No objectives yet" action={newButton}>
          For example: p95 latency under 4 seconds over the last hour, or fewer than 10% thumbs-down
          answers over a day.
        </Empty>
      ) : (
        <Section title="Objectives" actions={newButton}>
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Objective</th>
                  <th>Target</th>
                  <th className="num">Now</th>
                  <th>State</th>
                  <th>Checked</th>
                  <th>
                    <span className="visually-hidden">Actions</span>
                  </th>
                </tr>
              </thead>
              <tbody>
                {slos.rows.map((s) => {
                  const ind = indicatorOf(s.indicator);
                  const state = STATE[s.state];
                  return (
                    <tr key={s.id} data-muted={s.isEnabled ? undefined : true}>
                      <td>
                        <button type="button" className="row-link" onClick={() => setEditing(s)}>
                          {s.name}
                        </button>
                        <div className="faint">
                          {ind.label}, over {span(s.windowMinutes)}
                        </div>
                      </td>
                      <td className="num-cell">
                        {s.comparator === "lte" ? "at most" : "at least"} {ind.format(s.objective)}
                      </td>
                      <td className="num">{indicatorValue(ind, s.lastValue, s.isValuePartial)}</td>
                      <td>
                        {s.isEnabled ? (
                          <Mark tone={state.tone}>{state.label}</Mark>
                        ) : (
                          <span className="faint">Paused</span>
                        )}
                      </td>
                      <td className="faint">
                        {s.lastEvaluatedAt ? ago(s.lastEvaluatedAt) : "Not yet"}
                      </td>
                      <td className="num">
                        <button
                          type="button"
                          className="btn btn-sm btn-ghost"
                          disabled={toggle.isPending}
                          onClick={() => toggle.mutate(s)}
                        >
                          {s.isEnabled ? "Pause" : "Resume"}
                        </button>
                      </td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
            <LoadMore
              hasNext={slos.hasNextPage}
              isLoading={slos.isFetchingNextPage}
              onClick={() => slos.fetchNextPage()}
            />
          </div>
          {toggle.error ? <ErrorCallout error={toggle.error} /> : null}
        </Section>
      )}
      {editing ? (
        <SloDialog
          projectId={projectId}
          existing={editing === "new" ? null : editing}
          onClose={() => setEditing(null)}
        />
      ) : null}
    </>
  );
}

function Alerts({ projectId }: { projectId: string }) {
  const alerts = usePaged<Alert>(["alerts", projectId], `/v1/projects/${projectId}/alerts`);
  // The same cached list the objectives tab reads: an alert carries its objective's id, not its units.
  const slos = usePaged<Slo>(["slos", projectId], `/v1/projects/${projectId}/slos`);
  const alertValue = (a: Alert) => {
    const slo = slos.rows.find((s) => s.id === a.sloId);
    if (slo) return indicatorValue(indicatorOf(slo.indicator), a.value, a.isValuePartial);
    // The objective was deleted or is past the first page: show the number without units.
    if (a.value === null) return "—";
    return `${a.isValuePartial ? "at least " : ""}${a.value.toLocaleString()}`;
  };
  if (alerts.isPending) return <SkeletonRows rows={6} />;
  if (alerts.isError) return <ErrorCallout error={alerts.error} retry={() => alerts.refetch()} />;
  if (alerts.rows.length === 0) {
    return (
      <Empty title="No alerts">
        Nothing has missed its objective. Alerts appear here when one does.
      </Empty>
    );
  }
  return (
    <div className="table-wrap">
      <table className="table">
        <thead>
          <tr>
            <th>Objective</th>
            <th>State</th>
            <th className="num">Value</th>
            <th>Fired</th>
            <th>Resolved</th>
          </tr>
        </thead>
        <tbody>
          {alerts.rows.map((a) => (
            <tr key={a.id}>
              <td>{a.slo.name}</td>
              <td>
                {a.state === "firing" ? (
                  <Mark tone="fail">Firing</Mark>
                ) : (
                  <Mark tone="pass">Resolved</Mark>
                )}
              </td>
              <td className="num">{alertValue(a)}</td>
              <td>{when(a.firedAt)}</td>
              <td className="faint">{a.resolvedAt ? when(a.resolvedAt) : "Still firing"}</td>
            </tr>
          ))}
        </tbody>
      </table>
      <LoadMore
        hasNext={alerts.hasNextPage}
        isLoading={alerts.isFetchingNextPage}
        onClick={() => alerts.fetchNextPage()}
      />
    </div>
  );
}

/** Channels need the caller's role: members read them, owners and admins change them. */
function Channels({ projectId }: { projectId: string }) {
  const me = useMe();
  const project = useProject(projectId);
  if (me.isPending || project.isPending) return <SkeletonRows rows={3} />;
  if (project.isError)
    return <ErrorCallout error={project.error} retry={() => project.refetch()} />;
  const role = me.data?.orgs.find((o) => o.org.id === project.data.orgId)?.role;
  return <AlertChannels projectId={projectId} canManage={role === "owner" || role === "admin"} />;
}

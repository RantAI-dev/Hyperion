import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Interval } from "../../components/Interval";
import { GateMark, Mark } from "../../components/Mark";
import { PageHead, Section } from "../../components/Page";
import { api } from "../../lib/api";
import { ago, cost, count, direction, pp } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import { useProject } from "../../lib/session";
import type { Overview } from "../../lib/types";
import { RunsTable } from "../runs";

export function OverviewPage() {
  const projectId = useProjectId();
  const project = useProject(projectId);
  const base = `/p/${projectId}`;
  useTopbar([{ label: project.data?.name ?? "Project" }]);
  const overview = useQuery({
    queryKey: ["overview", projectId],
    queryFn: () => api.get<Overview>(`/v1/projects/${projectId}/overview`),
    refetchInterval: 15_000,
  });
  const navigate = useNavigate();

  if (overview.isPending) return <SkeletonRows rows={8} />;
  if (overview.isError)
    return <ErrorCallout error={overview.error} retry={() => overview.refetch()} />;
  const data = overview.data;

  return (
    <>
      <PageHead
        title={project.data?.name ?? "Overview"}
        description="How every agent in this project is doing, newest version first."
      />
      <p className="day-strip">
        In the last 24 hours: <strong>{count(data.tracesLast24h)}</strong> traces,{" "}
        <strong className={data.feedbackNegativeLast24h > 0 ? "is-bad" : undefined}>
          {count(data.feedbackNegativeLast24h)}
        </strong>{" "}
        thumbs-down,{" "}
        {data.costMicroUsdLast24h === null ? (
          "and no model call with a known price."
        ) : (
          <>
            <strong>{cost(data.costMicroUsdLast24h, data.isCostPartialLast24h)}</strong> spent on
            model calls in production
            {data.isCostPartialLast24h ? ", not counting models with no price" : ""}.
          </>
        )}
      </p>

      <Section
        title="Agents"
        actions={
          <Link to={`${base}/agents/new`} className="btn btn-sm">
            Add agent
          </Link>
        }
      >
        {data.targets.length === 0 ? (
          <Empty
            title="Connect your first agent"
            action={
              <Link to={`${base}/agents/new`} className="btn btn-primary">
                Add agent
              </Link>
            }
          >
            An agent is anything Hyperion can send a message to: an HTTP endpoint, an
            OpenAI-compatible model or an Anthropic model. Add one, attach a suite of test cases,
            and every published version gets a run and a comparison with the one before.
          </Empty>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Agent</th>
                  <th>Version</th>
                  <th>Pass rate (95% interval)</th>
                  <th className="num">Change</th>
                  <th>Gate</th>
                  <th>Alerts</th>
                  <th>Last run</th>
                </tr>
              </thead>
              <tbody>
                {data.targets.map((row) => {
                  const summary = row.latestRun?.summary;
                  return (
                    <tr
                      key={row.target.id}
                      data-href
                      onClick={() => navigate({ to: `${base}/agents/${row.target.id}` })}
                    >
                      <td>
                        <Link to={`${base}/agents/${row.target.id}`} className="row-link">
                          {row.target.name}
                        </Link>
                        <div className="faint data">{row.target.key}</div>
                      </td>
                      <td>
                        {row.latestVersion ? (
                          <>
                            v{row.latestVersion.version}
                            {row.latestVersion.label ? (
                              <span className="faint"> {row.latestVersion.label}</span>
                            ) : null}
                          </>
                        ) : (
                          <span className="faint">Not published</span>
                        )}
                      </td>
                      <td>
                        <Interval
                          value={summary?.passRate}
                          low={summary?.ciLow}
                          high={summary?.ciHigh}
                        />
                      </td>
                      <td className="num">
                        <span className="delta" data-dir={direction(row.passRateDelta)}>
                          {pp(row.passRateDelta)}
                        </span>
                      </td>
                      <td>
                        <GateMark isPassed={row.latestRun?.gateResult?.isPassed} />
                      </td>
                      <td>
                        {row.openAlerts > 0 ? (
                          <Mark tone="warn">{row.openAlerts} open</Mark>
                        ) : (
                          <span className="faint">None</span>
                        )}
                      </td>
                      <td className="faint">{ago(row.latestRun?.createdAt)}</td>
                    </tr>
                  );
                })}
              </tbody>
            </table>
          </div>
        )}
      </Section>

      <Section
        title="Recent runs"
        actions={
          <Link to={`${base}/runs`} className="btn btn-sm btn-ghost">
            All runs
          </Link>
        }
      >
        {data.recentRuns.length === 0 ? (
          <p className="muted">
            No runs yet. Runs start when an agent version is published, from the CLI with{" "}
            <code>hyperion eval run</code>, or from a suite page.
          </p>
        ) : (
          <RunsTable runs={data.recentRuns} projectId={projectId} />
        )}
      </Section>
    </>
  );
}

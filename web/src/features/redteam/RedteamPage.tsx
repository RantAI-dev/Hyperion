import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { RunStatusMark } from "../../components/Mark";
import { PageHead } from "../../components/Page";
import { api } from "../../lib/api";
import { ago } from "../../lib/format";
import { usePaged, useProjectId } from "../../lib/hooks";
import type { RedteamScan, Target } from "../../lib/types";

export function RedteamPage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const navigate = useNavigate();
  useTopbar([{ label: "Red team" }]);
  const scans = usePaged<RedteamScan>(
    ["redteam-scans", projectId],
    `/v1/projects/${projectId}/redteam/scans`,
    {},
    {
      refetchInterval: (rows) =>
        rows.some((s) => s.status === "queued" || s.status === "running") ? 4000 : false,
    },
  );
  const targets = useQuery({
    queryKey: ["targets-all", projectId],
    queryFn: () => api.get<{ data: Target[] }>(`/v1/projects/${projectId}/targets`, { limit: 200 }),
  });
  const targetName = (id: string) => targets.data?.data.find((t) => t.id === id)?.name ?? "Agent";
  return (
    <>
      <PageHead
        title="Red team"
        description="Attack your own agent before someone else does: prompt injection, data leaks, jailbreaks, unsafe tool use and cross-tenant access, in English and Indonesian. Each scan becomes a suite you can rerun on every version."
        actions={
          <Link to={`${base}/redteam/new`} className="btn btn-primary">
            New scan
          </Link>
        }
      />
      {scans.isPending ? (
        <SkeletonRows rows={6} />
      ) : scans.isError ? (
        <ErrorCallout error={scans.error} retry={() => scans.refetch()} />
      ) : scans.rows.length === 0 ? (
        <Empty
          title="No scans yet"
          action={
            <Link to={`${base}/redteam/new`} className="btn btn-primary">
              New scan
            </Link>
          }
        >
          A scan sends generated attacks to one agent and records every answer that gave in. Only
          agents marked as allowed for red teaming can be scanned.
        </Empty>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Agent</th>
                <th>Attacks</th>
                <th>Languages</th>
                <th>Status</th>
                <th className="num">Findings</th>
                <th>Started</th>
              </tr>
            </thead>
            <tbody>
              {scans.rows.map((s) => (
                <tr
                  key={s.id}
                  data-href
                  onClick={() => navigate({ to: `${base}/redteam/${s.id}` })}
                >
                  <td>
                    <Link to={`${base}/redteam/${s.id}`} className="row-link">
                      {targetName(s.targetId)}
                    </Link>
                  </td>
                  <td className="muted">
                    {s.config.plugins.length} kinds, {s.config.strategies.length} strategies
                  </td>
                  <td className="data">{s.config.languages.join(", ")}</td>
                  <td>
                    <RunStatusMark status={s.status} />
                  </td>
                  <td className="num">
                    {s.status === "succeeded" ? (
                      <span className={s.findingsCount > 0 ? "text-fail" : undefined}>
                        {s.findingsCount}
                      </span>
                    ) : (
                      <span className="faint">Pending</span>
                    )}
                  </td>
                  <td className="faint">{ago(s.createdAt)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <LoadMore
            hasNext={scans.hasNextPage}
            isLoading={scans.isFetchingNextPage}
            onClick={() => scans.fetchNextPage()}
          />
        </div>
      )}
    </>
  );
}

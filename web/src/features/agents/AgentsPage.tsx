import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { PageHead } from "../../components/Page";
import { ago } from "../../lib/format";
import { usePaged, useProjectId } from "../../lib/hooks";
import type { Target } from "../../lib/types";

const KIND_LABEL = {
  http: "HTTP endpoint",
  openai: "OpenAI-compatible",
  anthropic: "Anthropic",
  callback: "SDK callback",
};

export function AgentsPage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const navigate = useNavigate();
  const [showArchived, setShowArchived] = useState(false);
  useTopbar([{ label: "Agents" }]);
  const targets = usePaged<Target>(["targets", projectId], `/v1/projects/${projectId}/targets`, {
    includeArchived: showArchived || undefined,
  });
  return (
    <>
      <PageHead
        title="Agents"
        description="The agents and models this project evaluates. Each published version is measured and compared with the one before."
        actions={
          <Link to={`${base}/agents/new`} className="btn btn-primary">
            Add agent
          </Link>
        }
      />
      <div className="toolbar">
        <label className="checkbox">
          <input
            type="checkbox"
            checked={showArchived}
            onChange={(e) => setShowArchived(e.target.checked)}
          />
          Show archived
        </label>
      </div>
      {targets.isPending ? (
        <SkeletonRows rows={6} />
      ) : targets.isError ? (
        <ErrorCallout error={targets.error} retry={() => targets.refetch()} />
      ) : targets.rows.length === 0 ? (
        <Empty
          title="No agents yet"
          action={
            <Link to={`${base}/agents/new`} className="btn btn-primary">
              Add agent
            </Link>
          }
        >
          Add the agent you want to test. Hyperion calls it the way your users do, through its HTTP
          endpoint or its model API.
        </Empty>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Agent</th>
                <th>Connection</th>
                <th>Latest version</th>
                <th>Published</th>
                <th>Red team</th>
              </tr>
            </thead>
            <tbody>
              {targets.rows.map((t) => (
                <tr key={t.id} data-href onClick={() => navigate({ to: `${base}/agents/${t.id}` })}>
                  <td>
                    <Link to={`${base}/agents/${t.id}`} className="row-link">
                      {t.name}
                    </Link>
                    {t.isArchived ? (
                      <span className="tag" style={{ marginLeft: 8 }}>
                        archived
                      </span>
                    ) : null}
                    <div className="faint data">{t.key}</div>
                  </td>
                  <td>{KIND_LABEL[t.kind]}</td>
                  <td>
                    {t.latestVersion ? (
                      `v${t.latestVersion.version}`
                    ) : (
                      <span className="faint">Not published</span>
                    )}
                  </td>
                  <td className="faint">{ago(t.latestVersion?.publishedAt)}</td>
                  <td>
                    {t.isRedteamAllowed ? "Allowed" : <span className="faint">Not allowed</span>}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
          <LoadMore
            hasNext={targets.hasNextPage}
            isLoading={targets.isFetchingNextPage}
            onClick={() => targets.fetchNextPage()}
          />
        </div>
      )}
    </>
  );
}

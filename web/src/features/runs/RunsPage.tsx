import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { PageHead } from "../../components/Page";
import { usePaged, useProjectId } from "../../lib/hooks";
import type { Run, RunStatus } from "../../lib/types";
import { RunsTable } from "./RunsTable";

export function RunsPage() {
  const projectId = useProjectId();
  const [status, setStatus] = useState<RunStatus | "">("");
  useTopbar([{ label: "Runs" }]);
  const runs = usePaged<Run>(["runs", projectId], `/v1/projects/${projectId}/runs`, {
    status: status || undefined,
  });
  return (
    <>
      <PageHead
        title="Runs"
        description="Every time a suite ran against an agent version: on publish, from CI, on a schedule or by hand."
      />
      <div className="toolbar">
        <label className="visually-hidden" htmlFor="run-status">
          Status
        </label>
        <select
          id="run-status"
          className="select"
          value={status}
          onChange={(e) => setStatus(e.target.value as RunStatus | "")}
        >
          <option value="">Any status</option>
          <option value="queued">Queued</option>
          <option value="running">Running</option>
          <option value="succeeded">Finished</option>
          <option value="failed">Failed</option>
          <option value="cancelled">Cancelled</option>
        </select>
      </div>
      {runs.isPending ? (
        <SkeletonRows rows={8} />
      ) : runs.isError ? (
        <ErrorCallout error={runs.error} retry={() => runs.refetch()} />
      ) : runs.rows.length === 0 ? (
        <Empty title={status ? "No runs with this status" : "No runs yet"}>
          {status
            ? "Choose another status to see more runs."
            : "Publish an agent version, start a run from a suite, or run hyperion eval in CI."}
        </Empty>
      ) : (
        <>
          <RunsTable runs={runs.rows} projectId={projectId} />
          <LoadMore
            hasNext={runs.hasNextPage}
            isLoading={runs.isFetchingNextPage}
            onClick={() => runs.fetchNextPage()}
          />
        </>
      )}
    </>
  );
}

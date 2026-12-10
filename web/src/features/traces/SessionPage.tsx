import { useQuery } from "@tanstack/react-query";
import { Link, useParams } from "@tanstack/react-router";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Mark } from "../../components/Mark";
import { PageHead } from "../../components/Page";
import { api } from "../../lib/api";
import { ms, when } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { Trace } from "../../lib/types";

/** One conversation read top to bottom, each turn linking to its trace. */
export function SessionPage() {
  const projectId = useProjectId();
  const { sessionId } = useParams({ strict: false }) as { sessionId: string };
  const base = `/p/${projectId}`;
  const traces = useQuery({
    queryKey: ["session", projectId, sessionId],
    queryFn: () =>
      api.get<{ data: Trace[] }>(
        `/v1/projects/${projectId}/sessions/${encodeURIComponent(sessionId)}`,
      ),
  });
  useTopbar([{ label: "Traces", to: `${base}/traces` }, { label: "Conversation" }]);
  if (traces.isPending) return <SkeletonRows rows={10} />;
  if (traces.isError) return <ErrorCallout error={traces.error} retry={() => traces.refetch()} />;
  const turns = traces.data.data;
  const first = turns[0];
  return (
    <>
      <PageHead
        title="Conversation"
        description={
          <>
            <span className="data">{sessionId}</span>
            {first ? `, ${turns.length} turns from ${when(first.startedAt)}` : ""}
            {first?.externalUserId ? (
              <>
                , user <span className="data">{first.externalUserId}</span>
              </>
            ) : null}
          </>
        }
      />
      {turns.length === 0 ? (
        <Empty title="No turns">
          This conversation has no traces left; they may have passed the retention period.
        </Empty>
      ) : (
        <ol className="transcript">
          {turns.map((t) => (
            <li key={t.id} className="turn">
              <div className="turn-msg" data-role="user">
                <span className="turn-role">User</span>
                <p>{t.input ?? <span className="faint">No input recorded</span>}</p>
              </div>
              <div className="turn-msg" data-role="assistant">
                <span className="turn-role">
                  {t.targetKey ?? "Agent"}
                  {t.targetVersion !== null ? ` v${t.targetVersion}` : ""}
                </span>
                <p>{t.output ?? <span className="faint">No output recorded</span>}</p>
                <span className="turn-meta">
                  {t.status === "error" ? <Mark tone="fail">Error</Mark> : null}
                  {ms(t.durationMs)}
                  <Link to={`${base}/traces/${t.traceId}`}>Open trace</Link>
                </span>
              </div>
            </li>
          ))}
        </ol>
      )}
    </>
  );
}

import { useQuery } from "@tanstack/react-query";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { Section } from "../../components/Page";
import { api } from "../../lib/api";
import { when } from "../../lib/format";
import { usePaged } from "../../lib/hooks";
import type { AuditEvent, Member } from "../../lib/types";
import { actionText, actorText, subjectText } from "./auditText";

export function AuditLog({ orgId, projectId }: { orgId: string; projectId: string }) {
  const events = usePaged<AuditEvent>(["audit-events", orgId], `/v1/orgs/${orgId}/audit-events`);
  const members = useQuery({
    queryKey: ["members", orgId],
    queryFn: () => api.get<{ data: Member[] }>(`/v1/orgs/${orgId}/members`),
  });
  const names = new Map((members.data?.data ?? []).map((m) => [m.userId, m.name || m.email]));
  const scope = (e: AuditEvent) =>
    e.projectId === null
      ? "Organisation"
      : e.projectId === projectId
        ? "This project"
        : "Another project";

  return (
    <Section
      title="Audit log"
      description="Every change to settings, keys, agents, suites and monitors in this organisation, newest first. Secret values and request bodies are never recorded."
    >
      {events.isPending ? (
        <SkeletonRows rows={8} />
      ) : events.isError ? (
        <ErrorCallout error={events.error} retry={() => events.refetch()} />
      ) : events.rows.length === 0 ? (
        <Empty title="Nothing recorded yet">
          Changes appear here as soon as someone makes one.
        </Empty>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>When</th>
                <th>Who</th>
                <th>What</th>
                <th>Where</th>
              </tr>
            </thead>
            <tbody>
              {events.rows.map((e) => {
                const subject = subjectText(e);
                return (
                  <tr key={e.id}>
                    <td className="faint">
                      <span className="phrase">{when(e.createdAt)}</span>
                    </td>
                    <td>{actorText(e, names)}</td>
                    <td>
                      {actionText(e.action)}
                      {subject ? (
                        <div className={subject.isCode ? "faint data" : "faint"}>
                          {subject.text}
                        </div>
                      ) : null}
                    </td>
                    <td className="faint">{scope(e)}</td>
                  </tr>
                );
              })}
            </tbody>
          </table>
          <LoadMore
            hasNext={events.hasNextPage}
            isLoading={events.isFetchingNextPage}
            onClick={() => events.fetchNextPage()}
          />
        </div>
      )}
    </Section>
  );
}

import { useQuery } from "@tanstack/react-query";
import { Link, useNavigate, useParams } from "@tanstack/react-router";
import type { ReactNode } from "react";
import { useTopbar } from "../../app/Shell";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { PageHead, Section } from "../../components/Page";
import { api } from "../../lib/api";
import { ago, cost, count, truncate } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { EndUserDetail } from "../../lib/types";
import { checksPassed } from "./users";

/** One end user over the last 30 days: what they cost, how it went, and their recent conversations. */
export function UserPage() {
  const projectId = useProjectId();
  const navigate = useNavigate();
  const { externalUserId } = useParams({ strict: false }) as { externalUserId: string };
  const base = `/p/${projectId}`;
  const user = useQuery({
    queryKey: ["user", projectId, externalUserId],
    queryFn: () =>
      api.get<EndUserDetail>(
        `/v1/projects/${projectId}/users/${encodeURIComponent(externalUserId)}`,
      ),
  });
  useTopbar([
    { label: "Traces", to: `${base}/traces` },
    { label: "Users", to: `${base}/traces`, search: { view: "users" } },
    { label: truncate(externalUserId, 32) },
  ]);
  if (user.isPending) return <SkeletonRows rows={10} />;
  if (user.isError) return <ErrorCallout error={user.error} retry={() => user.refetch()} />;
  const u = user.data;
  const sessionPath = (id: string) => `${base}/sessions/${encodeURIComponent(id)}`;
  const facts: [string, ReactNode][] = [
    ["Traces", count(u.traceCount)],
    ["Conversations", count(u.sessionCount)],
    ["Errors", count(u.errorCount)],
    ["Checks passed", checksPassed(u.scores) ?? <span className="faint">Not scored</span>],
    ["Feedback", `${u.feedback.positive} up, ${u.feedback.negative} down`],
    ["Tokens", `${count(u.tokensInput)} in, ${count(u.tokensOutput)} out`],
    ["Cost", cost(u.costMicroUsd, u.isCostPartial)],
  ];
  return (
    <>
      <PageHead
        title={<span className="data">{externalUserId}</span>}
        description={
          u.lastSeenAt
            ? `Everything this user did in the last 30 days. First seen ${ago(u.firstSeenAt)}, last seen ${ago(u.lastSeenAt)}.`
            : "No activity in the last 30 days."
        }
        actions={
          <Link to={`${base}/traces`} search={{ user: externalUserId }} className="btn">
            Open their traces
          </Link>
        }
      />
      <dl className="facts facts-inline">
        {facts.map(([term, value]) => (
          <div key={term}>
            <dt>{term}</dt>
            <dd>{value}</dd>
          </div>
        ))}
      </dl>
      <Section
        title="Recent conversations"
        description="The 20 newest conversations this user took part in."
      >
        {u.recentSessions.length === 0 ? (
          <p className="faint">
            None. Their traces carry no <code>session.id</code>, or they had no conversations in the
            window.
          </p>
        ) : (
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Conversation</th>
                  <th className="num">Turns</th>
                  <th>Checks passed</th>
                  <th>Started</th>
                  <th>Last turn</th>
                </tr>
              </thead>
              <tbody>
                {u.recentSessions.map((s) => (
                  <tr
                    key={s.sessionId}
                    data-href
                    onClick={() => navigate({ to: sessionPath(s.sessionId) })}
                  >
                    <td>
                      <Link to={sessionPath(s.sessionId)} className="row-link data">
                        {truncate(s.sessionId, 36)}
                      </Link>
                    </td>
                    <td className="num">{s.traceCount}</td>
                    <td>
                      {checksPassed(s.scoreSummary) ?? <span className="faint">Not scored</span>}
                    </td>
                    <td className="faint">
                      <time dateTime={s.firstAt}>{ago(s.firstAt)}</time>
                    </td>
                    <td className="faint">
                      <time dateTime={s.lastAt}>{ago(s.lastAt)}</time>
                    </td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        )}
      </Section>
    </>
  );
}

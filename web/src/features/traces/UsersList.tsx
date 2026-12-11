import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { ago, cost, count, truncate } from "../../lib/format";
import { useDebounced, usePaged } from "../../lib/hooks";
import type { EndUser, UserSort } from "../../lib/types";
import { checksPassed, USER_SORTS, WINDOW_DAYS, type WindowDays, windowOf } from "./users";

/** The people behind the traces, by the user id the app sent, over a window of days. */
export function UsersList({ projectId }: { projectId: string }) {
  const navigate = useNavigate();
  const [q, setQ] = useState("");
  const prefix = useDebounced(q.trim());
  const [sort, setSort] = useState<UserSort>("last_seen");
  const [days, setDays] = useState<WindowDays>(30);
  // Read the clock once per choice, so the query key (and the cursor bound to it) stays put.
  const [range, setRange] = useState(() => windowOf(30));
  const users = usePaged<EndUser>(["users", projectId], `/v1/projects/${projectId}/users`, {
    ...range,
    q: prefix || undefined,
    sort,
  });
  const base = `/p/${projectId}`;
  const userPath = (id: string) => `${base}/users/${encodeURIComponent(id)}`;
  return (
    <>
      <search>
        <form className="toolbar" onSubmit={(e) => e.preventDefault()}>
          <label className="visually-hidden" htmlFor="user-q">
            Find a user
          </label>
          <input
            id="user-q"
            className="input"
            type="search"
            placeholder="User ID starts with"
            value={q}
            onChange={(e) => setQ(e.target.value)}
            maxLength={200}
          />
          <label className="visually-hidden" htmlFor="user-sort">
            Sort by
          </label>
          <select
            id="user-sort"
            className="select"
            value={sort}
            onChange={(e) => setSort(e.target.value as UserSort)}
          >
            {USER_SORTS.map(([id, label]) => (
              <option key={id} value={id}>
                {label}
              </option>
            ))}
          </select>
          <label className="visually-hidden" htmlFor="user-window">
            Activity window
          </label>
          <select
            id="user-window"
            className="select"
            value={days}
            onChange={(e) => {
              const next = Number(e.target.value) as WindowDays;
              setDays(next);
              setRange(windowOf(next));
            }}
          >
            {WINDOW_DAYS.map((d) => (
              <option key={d} value={d}>
                Last {d} days
              </option>
            ))}
          </select>
        </form>
      </search>
      {users.isPending ? (
        <SkeletonRows rows={10} />
      ) : users.isError ? (
        <ErrorCallout error={users.error} retry={() => users.refetch()} />
      ) : users.rows.length === 0 ? (
        prefix ? (
          <Empty title="No users match">
            No user ID starting with <span className="data">{prefix}</span> was active in the last{" "}
            {days} days.
          </Empty>
        ) : (
          <Empty title={`No users in the last ${days} days`}>
            Set <code>user.id</code> or <code>enduser.id</code> on your spans, and each person's
            traces, conversations, cost and feedback are grouped here.
          </Empty>
        )
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>User</th>
                <th>Last seen</th>
                <th className="num">Traces</th>
                <th className="num">Conversations</th>
                <th className="num">Errors</th>
                <th className="num">Thumbs down</th>
                <th>Checks passed</th>
                <th className="num">Cost</th>
              </tr>
            </thead>
            <tbody>
              {users.rows.map((u) => (
                <tr
                  key={u.externalUserId}
                  data-href
                  onClick={() => navigate({ to: userPath(u.externalUserId) })}
                >
                  <td>
                    <Link to={userPath(u.externalUserId)} className="row-link data">
                      {truncate(u.externalUserId, 40)}
                    </Link>
                  </td>
                  <td className="faint">
                    <time dateTime={u.lastSeenAt ?? undefined}>{ago(u.lastSeenAt)}</time>
                  </td>
                  <td className="num">{count(u.traceCount)}</td>
                  <td className="num">{count(u.sessionCount)}</td>
                  <td className="num">{count(u.errorCount)}</td>
                  <td className="num">{count(u.feedback.negative)}</td>
                  <td>{checksPassed(u.scores) ?? <span className="faint">Not scored</span>}</td>
                  <td className="num">{cost(u.costMicroUsd, u.isCostPartial)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <LoadMore
            hasNext={users.hasNextPage}
            isLoading={users.isFetchingNextPage}
            onClick={() => users.fetchNextPage()}
          />
        </div>
      )}
    </>
  );
}

import { Link, useNavigate, useSearch } from "@tanstack/react-router";
import { X } from "lucide-react";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { Mark } from "../../components/Mark";
import { PageHead } from "../../components/Page";
import { Tabs } from "../../components/Tabs";
import { ago, cost, count, ms, truncate } from "../../lib/format";
import { usePaged, useProjectId } from "../../lib/hooks";
import type { SessionRow, Trace } from "../../lib/types";
import { promptFilter } from "./prompts";
import { UsersList } from "./UsersList";
import { checksPassed, userFilter, VIEWS, type View, viewOf } from "./users";

export function TracesPage() {
  const projectId = useProjectId();
  // The tab lives in the URL so a link (or the back button) lands on the same tab.
  const view = viewOf(useSearch({ strict: false }));
  const navigate = useNavigate();
  const setView = (next: View) =>
    navigate({ to: ".", search: next === "traces" ? {} : { view: next }, replace: true });
  useTopbar([{ label: "Traces" }]);
  return (
    <>
      <PageHead
        title="Traces"
        description="Every call your agents made in production, sent over OpenTelemetry. Open one to see each step, then turn a bad answer into a test case."
        actions={
          <Link to={`/p/${projectId}/traces/connect`} className="btn">
            Connect an agent
          </Link>
        }
      />
      <Tabs label="Production traffic" tabs={VIEWS} value={view} onChange={setView} />
      {view === "traces" ? <TraceList projectId={projectId} /> : null}
      {view === "sessions" ? <SessionList projectId={projectId} /> : null}
      {view === "users" ? <UsersList projectId={projectId} /> : null}
    </>
  );
}

function TraceList({ projectId }: { projectId: string }) {
  const navigate = useNavigate();
  const search = useSearch({ strict: false });
  const { promptKey, promptVersion } = promptFilter(search);
  const user = userFilter(search);
  const [q, setQ] = useState("");
  const [query, setQuery] = useState("");
  const [status, setStatus] = useState("");
  const [feedback, setFeedback] = useState("");
  const traces = usePaged<Trace>(["traces", projectId], `/v1/projects/${projectId}/traces`, {
    q: query || undefined,
    status: status || undefined,
    hasFeedback: feedback === "negative" ? true : undefined,
    promptKey,
    promptVersion,
    externalUserId: user,
  });
  const base = `/p/${projectId}`;
  const isFiltered = Boolean(query || status || feedback || promptKey || user);
  const clear = (...keys: string[]) =>
    navigate({
      to: ".",
      search: (prev: Record<string, unknown>) =>
        Object.fromEntries(Object.entries(prev).filter(([k]) => !keys.includes(k))),
    });
  return (
    <>
      <search>
        <form
          className="toolbar"
          onSubmit={(e) => {
            e.preventDefault();
            setQuery(q.trim());
          }}
        >
          <label className="visually-hidden" htmlFor="trace-q">
            Search traces
          </label>
          <input
            id="trace-q"
            className="input"
            type="search"
            placeholder="Search input and output"
            value={q}
            onChange={(e) => setQ(e.target.value)}
          />
          <label className="visually-hidden" htmlFor="trace-status">
            Status
          </label>
          <select
            id="trace-status"
            className="select"
            value={status}
            onChange={(e) => setStatus(e.target.value)}
          >
            <option value="">Any status</option>
            <option value="error">Errors</option>
            <option value="ok">Succeeded</option>
          </select>
          <label className="visually-hidden" htmlFor="trace-feedback">
            Feedback
          </label>
          <select
            id="trace-feedback"
            className="select"
            value={feedback}
            onChange={(e) => setFeedback(e.target.value)}
          >
            <option value="">Any feedback</option>
            <option value="negative">With user feedback</option>
          </select>
          {promptKey ? (
            <span className="filter-pill">
              <span>
                Prompt <span className="data">{promptKey}</span>
                {promptVersion !== undefined ? ` v${promptVersion}` : ""}
              </span>
              <button
                type="button"
                className="filter-pill-clear"
                aria-label={`Show traces from every prompt, not only ${promptKey}`}
                onClick={() => clear("promptKey", "promptVersion")}
              >
                <X size={14} aria-hidden="true" />
              </button>
            </span>
          ) : null}
          {user ? (
            <span className="filter-pill">
              <span>
                User <span className="data">{truncate(user, 40)}</span>
              </span>
              <button
                type="button"
                className="filter-pill-clear"
                aria-label={`Show traces from every user, not only ${user}`}
                onClick={() => clear("user")}
              >
                <X size={14} aria-hidden="true" />
              </button>
            </span>
          ) : null}
        </form>
      </search>
      {traces.isPending ? (
        <SkeletonRows rows={10} />
      ) : traces.isError ? (
        <ErrorCallout error={traces.error} retry={() => traces.refetch()} />
      ) : traces.rows.length === 0 ? (
        isFiltered ? (
          <Empty title="No traces match">Clear the search or change the filters.</Empty>
        ) : (
          <Empty
            title="No traces yet"
            action={
              <Link to={`${base}/traces/connect`} className="btn btn-primary">
                Connect an agent
              </Link>
            }
          >
            Point any OpenTelemetry exporter at <code>/otlp/v1/traces</code> with an API key that
            can ingest. OpenAI, Anthropic, LangChain and Vercel AI SDK instrumentation work as they
            are.
          </Empty>
        )
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Trace</th>
                <th>Input</th>
                <th>Agent</th>
                <th className="num">Duration</th>
                <th className="num">Tokens</th>
                <th className="num">Cost</th>
                <th>Started</th>
              </tr>
            </thead>
            <tbody>
              {traces.rows.map((t) => (
                <tr
                  key={t.id}
                  data-href
                  onClick={() => navigate({ to: `${base}/traces/${t.traceId}` })}
                >
                  <td>
                    <Link to={`${base}/traces/${t.traceId}`} className="row-link">
                      {t.name || "Untitled"}
                    </Link>
                    {t.status === "error" ? (
                      <div>
                        <Mark tone="fail">Error</Mark>
                      </div>
                    ) : null}
                  </td>
                  <td className="muted">
                    {truncate(t.input, 80) || <span className="faint">No input recorded</span>}
                  </td>
                  <td>
                    {t.targetKey ? (
                      <span className="data">
                        {t.targetKey}
                        {t.targetVersion !== null ? ` v${t.targetVersion}` : ""}
                      </span>
                    ) : (
                      <span className="faint">Not set</span>
                    )}
                  </td>
                  <td className="num">{ms(t.durationMs)}</td>
                  <td className="num">{count(t.tokensInput + t.tokensOutput)}</td>
                  <td className="num">{cost(t.costMicroUsd, t.isCostPartial)}</td>
                  <td className="faint">{ago(t.startedAt)}</td>
                </tr>
              ))}
            </tbody>
          </table>
          <LoadMore
            hasNext={traces.hasNextPage}
            isLoading={traces.isFetchingNextPage}
            onClick={() => traces.fetchNextPage()}
          />
        </div>
      )}
    </>
  );
}

function SessionList({ projectId }: { projectId: string }) {
  const navigate = useNavigate();
  const sessions = usePaged<SessionRow>(
    ["sessions", projectId],
    `/v1/projects/${projectId}/sessions`,
  );
  const base = `/p/${projectId}`;
  if (sessions.isPending) return <SkeletonRows rows={10} />;
  if (sessions.isError)
    return <ErrorCallout error={sessions.error} retry={() => sessions.refetch()} />;
  if (sessions.rows.length === 0) {
    return (
      <Empty title="No conversations yet">
        Set <code>session.id</code> on your spans and the traces of one conversation are grouped
        here.
      </Empty>
    );
  }
  return (
    <div className="table-wrap">
      <table className="table">
        <thead>
          <tr>
            <th>Conversation</th>
            <th>User</th>
            <th className="num">Turns</th>
            <th>Checks passed</th>
            <th>Started</th>
            <th>Last turn</th>
          </tr>
        </thead>
        <tbody>
          {sessions.rows.map((s) => (
            <tr
              key={s.sessionId}
              data-href
              onClick={() =>
                navigate({ to: `${base}/sessions/${encodeURIComponent(s.sessionId)}` })
              }
            >
              <td>
                <Link
                  to={`${base}/sessions/${encodeURIComponent(s.sessionId)}`}
                  className="row-link data"
                >
                  {truncate(s.sessionId, 36)}
                </Link>
              </td>
              <td className="data">
                {s.externalUserId ?? <span className="faint">Anonymous</span>}
              </td>
              <td className="num">{s.traceCount}</td>
              <td>{checksPassed(s.scoreSummary) ?? <span className="faint">Not scored</span>}</td>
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
      <LoadMore
        hasNext={sessions.hasNextPage}
        isLoading={sessions.isFetchingNextPage}
        onClick={() => sessions.fetchNextPage()}
      />
    </div>
  );
}

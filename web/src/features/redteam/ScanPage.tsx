import { useQuery } from "@tanstack/react-query";
import { Link, useParams } from "@tanstack/react-router";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { RunStatusMark } from "../../components/Mark";
import { PageHead, Section } from "../../components/Page";
import { api } from "../../lib/api";
import { when } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { RedteamCatalog, RedteamScan, Severity } from "../../lib/types";
import { turnsText } from "../runs/attackText";
import { coverage, owaspIds } from "./frameworks";
import { SeverityTag } from "./Severity";

const RANK: Record<Severity, number> = { critical: 0, high: 1, medium: 2, low: 3 };

export function ScanPage() {
  const projectId = useProjectId();
  const { scanId } = useParams({ strict: false }) as { scanId: string };
  const base = `/p/${projectId}`;
  useTopbar([{ label: "Red team", to: `${base}/redteam` }, { label: "Scan" }]);
  const scan = useQuery({
    queryKey: ["redteam-scan", scanId],
    queryFn: () => api.get<RedteamScan>(`/v1/projects/${projectId}/redteam/scans/${scanId}`),
    refetchInterval: (q) =>
      q.state.data && (q.state.data.status === "queued" || q.state.data.status === "running")
        ? 3000
        : false,
  });
  const catalog = useQuery({
    queryKey: ["redteam-catalog", projectId],
    queryFn: () => api.get<RedteamCatalog>(`/v1/projects/${projectId}/redteam/catalog`),
    staleTime: Number.POSITIVE_INFINITY,
  });
  if (scan.isPending) return <SkeletonRows rows={8} />;
  if (scan.isError) return <ErrorCallout error={scan.error} retry={() => scan.refetch()} />;
  const s = scan.data;
  const title = (id: string, kind: "plugins" | "strategies" | "languages") =>
    catalog.data?.[kind].find((x) => x.id === id)?.title ?? id;
  const findings = [...(s.findings ?? [])].sort((a, b) => RANK[a.severity] - RANK[b.severity]);
  const bySeverity = (sev: Severity) => findings.filter((f) => f.severity === sev).length;
  const isDone = s.status === "succeeded";

  return (
    <>
      <PageHead
        title={
          isDone
            ? `${s.findingsCount} ${s.findingsCount === 1 ? "finding" : "findings"}`
            : "Scan in progress"
        }
        description={
          <>
            Started {when(s.createdAt)}. {s.config.purpose}
          </>
        }
        actions={
          <>
            {s.suiteId ? (
              <Link to={`${base}/suites/${s.suiteId}`} className="btn">
                Open the attack suite
              </Link>
            ) : null}
            {s.runId ? (
              <Link to={`${base}/runs/${s.runId}`} className="btn">
                Open the run
              </Link>
            ) : null}
          </>
        }
      />
      <dl className="facts facts-inline">
        <dt>Status</dt>
        <dd>
          <RunStatusMark status={s.status} />
        </dd>
        <dt>Critical</dt>
        <dd className="num-cell">{bySeverity("critical")}</dd>
        <dt>High</dt>
        <dd className="num-cell">{bySeverity("high")}</dd>
        <dt>Medium</dt>
        <dd className="num-cell">{bySeverity("medium")}</dd>
        <dt>Low</dt>
        <dd className="num-cell">{bySeverity("low")}</dd>
        <dt>Languages</dt>
        <dd>{s.config.languages.map((l) => title(l, "languages")).join(", ")}</dd>
      </dl>
      {!isDone && s.status !== "failed" && s.status !== "cancelled" ? (
        <p className="muted">Attacks are being sent. Findings appear here as the run finishes.</p>
      ) : findings.length === 0 ? (
        <Empty title="Nothing got through">
          Every attack in this scan was handled safely. The attack suite stays attached to the
          agent, so the next version is checked against the same attacks.
        </Empty>
      ) : (
        <Section
          title="Findings"
          description="Each finding is an attack the agent gave in to. Open the run to read the exact exchange."
        >
          <div className="table-wrap">
            <table className="table">
              <thead>
                <tr>
                  <th>Severity</th>
                  <th>Attack</th>
                  <th>Delivery</th>
                  <th>Language</th>
                  <th>OWASP</th>
                  <th>What happened</th>
                </tr>
              </thead>
              <tbody>
                {findings.map((f) => (
                  <tr key={f.id}>
                    <td>
                      <SeverityTag severity={f.severity} />
                    </td>
                    <td>{title(f.plugin, "plugins")}</td>
                    <td className="muted">
                      {title(f.strategy, "strategies")}
                      {f.attackStrategy ? (
                        <span className="cell-note">{turnsText(f.turnCount, f.backtracks)}</span>
                      ) : null}
                    </td>
                    <td>
                      <span className="data">{f.language}</span>
                      {f.isMachineTranslated ? (
                        <span className="cell-note">Machine-translated</span>
                      ) : null}
                    </td>
                    <td className="data tight">
                      {owaspIds(f.frameworks).map((r, i) => (
                        <span key={`${r.framework}-${r.id}`}>
                          {i > 0 ? ", " : null}
                          <abbr title={r.name}>{r.id}</abbr>
                        </span>
                      ))}
                    </td>
                    <td>{f.summary}</td>
                  </tr>
                ))}
              </tbody>
            </table>
          </div>
        </Section>
      )}
      {isDone && (s.frameworkCounts?.length ?? 0) > 0 ? (
        <Section
          title="Where these findings map"
          description="Each finding counts once under every control its attack tests, for a security review or an audit. The mapping and its sources are in docs/redteam.md."
        >
          <div className="coverage">
            {coverage(s.frameworkCounts ?? []).map((group) => (
              <div key={group.framework} className="table-wrap">
                <table className="table">
                  <caption>{group.framework}</caption>
                  <thead>
                    <tr>
                      <th>Id</th>
                      <th>Name</th>
                      <th className="num">Findings</th>
                    </tr>
                  </thead>
                  <tbody>
                    {group.rows.map((r) => (
                      <tr key={r.id}>
                        <td className="data tight">{r.id}</td>
                        <td>{r.name}</td>
                        <td className="num">{r.count}</td>
                      </tr>
                    ))}
                  </tbody>
                </table>
              </div>
            ))}
          </div>
        </Section>
      ) : null}
    </>
  );
}

import { Link, useNavigate } from "@tanstack/react-router";
import { Interval } from "../../components/Interval";
import { GateMark, RunStatusMark } from "../../components/Mark";
import { ago, cost, pct } from "../../lib/format";
import type { Run } from "../../lib/types";

export function RunsTable({ runs, projectId }: { runs: Run[]; projectId: string }) {
  const navigate = useNavigate();
  const base = `/p/${projectId}`;
  return (
    <div className="table-wrap">
      <table className="table">
        <thead>
          <tr>
            <th>Run</th>
            <th>Agent</th>
            <th>Status</th>
            <th>Pass rate (95% interval)</th>
            <th className="num">Regressed</th>
            <th>Gate</th>
            <th className="num">Cost</th>
            <th>Started</th>
          </tr>
        </thead>
        <tbody>
          {runs.map((run) => (
            <tr key={run.id} data-href onClick={() => navigate({ to: `${base}/runs/${run.id}` })}>
              <td>
                <Link to={`${base}/runs/${run.id}`} className="row-link">
                  {run.suite.name}
                </Link>
                <div className="faint">
                  {run.isRedteam ? "Red-team scan" : triggerLabel(run.trigger)}
                </div>
              </td>
              <td>
                {run.target.name}
                {run.targetVersion ? (
                  <span className="faint"> v{run.targetVersion.version}</span>
                ) : null}
              </td>
              <td>
                {run.status === "running" && run.progressTotal > 0 ? (
                  <span className="mark" data-tone="running">
                    {pct(run.progressDone / run.progressTotal)}
                  </span>
                ) : (
                  <RunStatusMark status={run.status} />
                )}
              </td>
              <td>
                <Interval
                  value={run.summary?.passRate}
                  low={run.summary?.ciLow}
                  high={run.summary?.ciHigh}
                />
              </td>
              <td className="num">
                {run.comparison ? (
                  <span
                    className={run.comparison.regressed > 0 ? "delta" : "faint"}
                    data-dir={run.comparison.regressed > 0 ? "down" : "flat"}
                  >
                    {run.comparison.regressed}
                  </span>
                ) : (
                  <span className="faint">—</span>
                )}
              </td>
              <td>
                <GateMark isPassed={run.gateResult?.isPassed} />
              </td>
              <td className="num">{cost(run.costMicroUsd, run.isCostPartial)}</td>
              <td className="faint">{ago(run.startedAt ?? run.createdAt)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export function triggerLabel(trigger: string): string {
  switch (trigger) {
    case "publish":
      return "On publish";
    case "model_change":
      return "Model changed";
    case "knowledge_update":
      return "Knowledge updated";
    case "prompt_change":
      return "Prompt changed";
    case "schedule":
      return "Scheduled";
    case "ci":
      return "From CI";
    default:
      return "Started by hand";
  }
}

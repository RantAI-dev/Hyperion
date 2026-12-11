import { PassMark } from "../../components/Mark";
import type { Score } from "../../lib/types";

/** Scores as one row each: the metric, its value, the verdict and the judge's reason. */
export function ScoreTable({ scores }: { scores: Score[] }) {
  return (
    <table className="table">
      <tbody>
        {scores.map((s) => (
          <tr key={s.id}>
            <td className="data">{s.metric}</td>
            <td className="num">{s.value.toFixed(2)}</td>
            <td>
              <PassMark isPassed={s.isPassed} />
            </td>
            <td className="muted">{s.reason}</td>
          </tr>
        ))}
      </tbody>
    </table>
  );
}

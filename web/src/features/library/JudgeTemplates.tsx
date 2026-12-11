import { useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Mark } from "../../components/Mark";
import { api } from "../../lib/api";
import type { Judge, JudgeTemplate, Page } from "../../lib/types";
import { TemplateDialog } from "./TemplateDialog";
import { agreementTone, latestTemplates, needsPhrase, templateAgreement } from "./templates";

/** The ready-made judges, with how well one of the project's judges agrees with people on each. */
export function JudgeTemplates({ projectId, judges }: { projectId: string; judges: Judge[] }) {
  const templates = useQuery({
    queryKey: ["judge-templates"],
    queryFn: () => api.get<Page<JudgeTemplate>>("/v1/judge-templates", { limit: 200 }),
    staleTime: Number.POSITIVE_INFINITY,
  });
  const [judgeId, setJudgeId] = useState(
    () => (judges.find((j) => j.isDefault) ?? judges[0])?.id ?? "",
  );
  const judge = judges.find((j) => j.id === judgeId);
  const [open, setOpen] = useState<JudgeTemplate | null>(null);
  if (templates.isPending) return <SkeletonRows rows={8} />;
  if (templates.isError)
    return <ErrorCallout error={templates.error} retry={() => templates.refetch()} />;
  const list = latestTemplates(templates.data.data);
  if (list.length === 0) return <Empty title="No ready-made judges in this build" />;
  return (
    <>
      <p className="muted tab-intro">
        Each one is a rubric with examples a person scored in English and Indonesian. Add one to a
        judge to measure how often your model agrees with those scores, then use it in any suite.
      </p>
      {judges.length > 0 ? (
        <div className="toolbar">
          <label htmlFor="template-judge" className="inline-field">
            <span>Agreement of</span>
            <select
              id="template-judge"
              className="select"
              value={judgeId}
              onChange={(e) => setJudgeId(e.target.value)}
            >
              {judges.map((j) => (
                <option key={j.id} value={j.id}>
                  {j.name}
                </option>
              ))}
            </select>
          </label>
        </div>
      ) : null}
      <div className="table-wrap">
        <table className="table">
          <thead>
            <tr>
              <th>Judge</th>
              <th>What it scores</th>
              <th>Needs</th>
              <th className="num">Agreement</th>
            </tr>
          </thead>
          <tbody>
            {list.map((t) => {
              const agreement = templateAgreement(judge, t);
              return (
                <tr key={t.key} data-href onClick={() => setOpen(t)}>
                  <td>
                    <button
                      type="button"
                      className="row-link"
                      onClick={(e) => {
                        e.stopPropagation();
                        setOpen(t);
                      }}
                    >
                      {t.name.en}
                    </button>
                    <div className="faint data">
                      {t.key} v{t.version}
                    </div>
                  </td>
                  <td className="muted template-description">{t.description.en}</td>
                  <td className="muted">{needsPhrase(t.needs)}</td>
                  <td className="num">
                    {agreement ? (
                      <Mark tone={agreementTone(agreement.cohenKappa)}>
                        {agreement.cohenKappa === null
                          ? "n/a"
                          : `κ ${agreement.cohenKappa.toFixed(2)}`}
                      </Mark>
                    ) : (
                      <span className="faint">Not measured</span>
                    )}
                  </td>
                </tr>
              );
            })}
          </tbody>
        </table>
      </div>
      {open ? (
        <TemplateDialog
          projectId={projectId}
          template={open}
          judges={judges}
          judgeId={judgeId}
          onClose={() => setOpen(null)}
        />
      ) : null}
    </>
  );
}

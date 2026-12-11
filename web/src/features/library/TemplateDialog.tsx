import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link } from "@tanstack/react-router";
import { useState } from "react";
import { CodeBlock } from "../../components/CodeBlock";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Mark } from "../../components/Mark";
import { Tabs } from "../../components/Tabs";
import { useToast } from "../../components/Toast";
import { api } from "../../lib/api";
import { pct, truncate } from "../../lib/format";
import type { Judge, JudgeTemplate, JudgeTemplateDetail } from "../../lib/types";
import {
  agreementTone,
  examplesIn,
  needsPhrase,
  templateAgreement,
  templateYaml,
  verdictOf,
} from "./templates";

const LANGUAGES = [
  ["en", "English"],
  ["id", "Indonesian"],
] as const;
type Language = (typeof LANGUAGES)[number][0];

const VERDICT: Record<ReturnType<typeof verdictOf>, ["pass" | "warn" | "fail", string]> = {
  pass: ["pass", "Passes"],
  borderline: ["warn", "Borderline"],
  fail: ["fail", "Fails"],
};

/** One template: its rubric and scored examples in either language, and adding it to a judge. */
export function TemplateDialog({
  projectId,
  template,
  judges,
  judgeId: initialJudgeId,
  onClose,
}: {
  projectId: string;
  template: JudgeTemplate;
  judges: Judge[];
  judgeId: string;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const [language, setLanguage] = useState<Language>("en");
  const [judgeId, setJudgeId] = useState(initialJudgeId);
  const judge = judges.find((j) => j.id === judgeId);
  const detail = useQuery({
    queryKey: ["judge-template", template.key, template.version],
    queryFn: () =>
      api.get<JudgeTemplateDetail>(`/v1/judge-templates/${encodeURIComponent(template.key)}`, {
        version: template.version,
      }),
    staleTime: Number.POSITIVE_INFINITY,
  });
  const install = useMutation({
    mutationFn: () =>
      api.post<{ jobId: string; added: number }>(
        `/v1/projects/${projectId}/judges/${judgeId}/templates`,
        { template: template.key, version: template.version },
      ),
    onSuccess: ({ added }) => {
      client.invalidateQueries({ queryKey: ["judges", projectId] });
      toast(
        added > 0
          ? `Added ${added} examples to ${judge?.name ?? "the judge"}. Agreement updates when calibration finishes.`
          : `${judge?.name ?? "The judge"} already has these examples. Calibrating again.`,
      );
      onClose();
    },
  });
  const agreement = templateAgreement(judge, template);
  const rubric = detail.data?.assertion.rubric?.[language];
  return (
    <Dialog
      open
      onClose={onClose}
      title={template.name[language]}
      size="wide"
      footer={
        judges.length === 0 ? (
          <>
            <span className="muted" style={{ marginRight: "auto" }}>
              Add a judge first to measure its agreement.
            </span>
            <Link to={`/p/${projectId}/judges`} className="btn" onClick={onClose}>
              Close
            </Link>
          </>
        ) : (
          <>
            <label className="inline-field" style={{ marginRight: "auto" }}>
              <span>Add to</span>
              <select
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
            <button type="button" className="btn btn-ghost" onClick={onClose}>
              Cancel
            </button>
            <button
              type="button"
              className="btn btn-primary"
              disabled={!judgeId || install.isPending}
              data-loading={install.isPending}
              onClick={() => install.mutate()}
            >
              Add and calibrate
            </button>
          </>
        )
      }
    >
      <div className="form-grid template-detail">
        <p>{template.description[language]}</p>
        <Tabs label="Language" tabs={LANGUAGES} value={language} onChange={setLanguage} />
        <dl className="facts">
          <dt>Needs</dt>
          <dd>{needsPhrase(template.needs)}</dd>
          <dt>Passes at</dt>
          <dd>{template.threshold.toFixed(2)}</dd>
          <dt>Version</dt>
          <dd>{template.version}. A suite pinned to it keeps this rubric and these examples.</dd>
          <dt>Agreement</dt>
          <dd>
            {agreement ? (
              <>
                <Mark tone={agreementTone(agreement.cohenKappa)}>
                  {agreement.cohenKappa === null ? "n/a" : `κ ${agreement.cohenKappa.toFixed(2)}`}
                </Mark>{" "}
                {judge?.name} agrees on {pct(agreement.accuracy)} of {agreement.n} examples
                {agreement.byLanguage[language]
                  ? `, ${pct(agreement.byLanguage[language].accuracy)} in ${language === "en" ? "English" : "Indonesian"}`
                  : ""}
                .
              </>
            ) : (
              <span className="faint">Not measured for {judge?.name ?? "any judge"} yet.</span>
            )}
          </dd>
        </dl>
        {rubric ? (
          <section aria-label="Rubric">
            <h3 className="field-label">Rubric</h3>
            <p className="template-rubric">{rubric}</p>
          </section>
        ) : null}
        <section aria-label="Use it in a suite">
          <h3 className="field-label">Use it in a suite</h3>
          <CodeBlock code={templateYaml(template, language)} label="suite assertion" />
        </section>
        <section aria-label="Scored examples">
          <h3 className="field-label">Examples a person scored</h3>
          {detail.isPending ? (
            <SkeletonRows rows={4} />
          ) : detail.isError ? (
            <ErrorCallout error={detail.error} retry={() => detail.refetch()} />
          ) : (
            <ol className="template-examples">
              {examplesIn(detail.data, language).map((e) => {
                const [tone, word] = VERDICT[verdictOf(e.human)];
                return (
                  <li key={`${e.input}|${e.output}`}>
                    <div className="template-example-head">
                      <Mark tone={tone}>{word}</Mark>
                      <span className="faint">scored {e.human.toFixed(2)}</span>
                    </div>
                    <p>
                      <span className="turn-role">User</span> {truncate(e.input, 280)}
                    </p>
                    {e.context.length > 0 ? (
                      <p className="muted">
                        <span className="turn-role">Context</span>{" "}
                        {truncate(e.context.join(" "), 280)}
                      </p>
                    ) : null}
                    {e.toolCalls.length > 0 ? (
                      <p className="muted">
                        <span className="turn-role">Tools</span>{" "}
                        <span className="data">{e.toolCalls.map((c) => c.name).join(", ")}</span>
                      </p>
                    ) : null}
                    <p>
                      <span className="turn-role">Agent</span> {truncate(e.output, 280)}
                    </p>
                    <p className="muted">{e.why}</p>
                  </li>
                );
              })}
            </ol>
          )}
        </section>
        {install.error ? <ErrorCallout error={install.error} /> : null}
      </div>
    </Dialog>
  );
}

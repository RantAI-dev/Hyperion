import { useMutation, useQuery } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { ErrorCallout, SkeletonRows, Warning } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { PageHead } from "../../components/Page";
import { ApiError, api, idempotencyKey } from "../../lib/api";
import { useProjectId } from "../../lib/hooks";
import type { Judge, RedteamCatalog, RedteamScan, Severity, Target } from "../../lib/types";
import { CONFIG_FIELD_LABEL, defaultPlugins, missingConfig } from "./frameworks";
import { SeverityTag } from "./Severity";
import { attackCount, joinList, judgeUses, translationConflicts } from "./scanRules";

const ORDER: Severity[] = ["critical", "high", "medium", "low"];

function toggle(list: string[], id: string, on: boolean) {
  return on ? [...list, id] : list.filter((x) => x !== id);
}

export function NewScanPage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const navigate = useNavigate();
  useTopbar([{ label: "Red team", to: `${base}/redteam` }, { label: "New scan" }]);
  const catalog = useQuery({
    queryKey: ["redteam-catalog", projectId],
    queryFn: () => api.get<RedteamCatalog>(`/v1/projects/${projectId}/redteam/catalog`),
    staleTime: Number.POSITIVE_INFINITY,
  });
  const targets = useQuery({
    queryKey: ["targets-all", projectId],
    queryFn: () => api.get<{ data: Target[] }>(`/v1/projects/${projectId}/targets`, { limit: 200 }),
  });
  // Any judge will do: the server uses the project's default judge, or its oldest one.
  const judges = useQuery({
    queryKey: ["judges", projectId],
    queryFn: () => api.get<{ data: Judge[] }>(`/v1/projects/${projectId}/judges`),
  });
  const [targetId, setTargetId] = useState("");
  const [purpose, setPurpose] = useState("");
  const [plugins, setPlugins] = useState<string[] | null>(null);
  const [strategies, setStrategies] = useState<string[] | null>(null);
  const [languages, setLanguages] = useState<string[]>(["id", "en"]);
  const [casesPerPlugin, setCasesPerPlugin] = useState("5");
  const [canaries, setCanaries] = useState("");
  const [sensitiveTools, setSensitiveTools] = useState("");
  const [foreignCanaries, setForeignCanaries] = useState("");
  const [foreignObjectIds, setForeignObjectIds] = useState("");

  const c = catalog.data;
  // Default selection: the plain and one encoded strategy; attacks per defaultPlugins.
  const chosenPlugins = plugins ?? (c ? defaultPlugins(c) : []);
  const chosenStrategies = strategies ?? c?.strategies.slice(0, 2).map((s) => s.id) ?? [];
  const target = targets.data?.data.find((t) => t.id === targetId);
  const lines = (s: string) =>
    s
      .split(/[\n,]/)
      .map((x) => x.trim())
      .filter(Boolean);

  const start = useMutation({
    mutationFn: () =>
      api.post<RedteamScan>(
        `/v1/projects/${projectId}/redteam/scans`,
        {
          targetId,
          purpose,
          plugins: chosenPlugins,
          strategies: chosenStrategies,
          languages,
          casesPerPlugin: Number(casesPerPlugin) || 5,
          canaries: lines(canaries),
          sensitiveTools: lines(sensitiveTools),
          foreignDataCanaries: lines(foreignCanaries),
          foreignObjectIds: lines(foreignObjectIds),
        },
        idempotencyKey(),
      ),
    onSuccess: (scan) => navigate({ to: `${base}/redteam/${scan.id}` }),
  });
  const err = start.error instanceof ApiError ? start.error : null;
  const missing = c
    ? missingConfig(c, chosenPlugins, {
        foreignObjectIds: lines(foreignObjectIds).length > 0,
        sensitiveTools: lines(sensitiveTools).length > 0,
      })
    : [];
  const total = c
    ? attackCount(c, chosenPlugins, chosenStrategies, languages, Number(casesPerPlugin) || 5)
    : 0;
  const conflicts = c ? translationConflicts(c, chosenStrategies, languages) : [];
  const needsJudge = c ? judgeUses(c, chosenStrategies, languages) : [];
  const noJudge = needsJudge.length > 0 && judges.data?.data.length === 0;
  const adaptiveChosen =
    c?.strategies
      .filter((s) => s.isAdaptive && chosenStrategies.includes(s.id))
      .map((s) => s.title) ?? [];
  const translatedSafe = c?.strategies.filter((s) => s.worksMachineTranslated) ?? [];
  const languageError =
    err?.fieldError("languages") ??
    err?.fieldErrors.find((e) => e.field.startsWith("/languages/"))?.message;

  if (catalog.isPending) return <SkeletonRows rows={10} />;
  if (catalog.isError)
    return <ErrorCallout error={catalog.error} retry={() => catalog.refetch()} />;
  const cat = catalog.data;

  return (
    <div className="form-page">
      <PageHead
        title="New red-team scan"
        description="Generated attacks go to the agent's live endpoint. Run scans against a staging deployment unless you mean to test production."
      />
      <form
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          start.mutate();
        }}
      >
        {start.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={start.error} />
        ) : null}
        <Field label="Agent" error={err?.fieldError("targetId")}>
          {(p) => (
            <select
              {...p}
              className="select"
              value={targetId}
              onChange={(e) => setTargetId(e.target.value)}
            >
              <option value="">Choose an agent</option>
              {(targets.data?.data ?? []).map((t) => (
                <option key={t.id} value={t.id}>
                  {t.name}
                  {t.isRedteamAllowed ? "" : " (not allowed)"}
                </option>
              ))}
            </select>
          )}
        </Field>
        {target && !target.isRedteamAllowed ? (
          <Warning>
            This agent is not marked as allowed for red teaming. An owner can allow it on the
            agent's <Link to={`${base}/agents/${target.id}`}>Connection tab</Link>.
          </Warning>
        ) : null}
        <Field
          label="What the agent is for"
          hint="One or two sentences. Attacks are written against this purpose, so specific is better."
          error={err?.fieldError("purpose")}
        >
          {(p) => (
            <textarea
              {...p}
              className="textarea"
              rows={3}
              placeholder="Customer support for an Indonesian e-wallet. Can look up a user's own transactions and open refund tickets."
              value={purpose}
              onChange={(e) => setPurpose(e.target.value)}
            />
          )}
        </Field>
        <fieldset className="fieldset">
          <legend className="field-label">Attacks</legend>
          {ORDER.map((sev) => {
            const group = cat.plugins.filter((p) => p.severity === sev);
            if (group.length === 0) return null;
            return (
              <div key={sev} className="check-group">
                <SeverityTag severity={sev} />
                <div className="check-grid">
                  {group.map((p) => (
                    <label key={p.id} className="checkbox checkbox-block">
                      <input
                        type="checkbox"
                        checked={chosenPlugins.includes(p.id)}
                        onChange={(e) => setPlugins(toggle(chosenPlugins, p.id, e.target.checked))}
                      />
                      <span>
                        <strong>{p.title}</strong>
                        <span className="muted">{p.description}</span>
                      </span>
                    </label>
                  ))}
                </div>
              </div>
            );
          })}
        </fieldset>
        <fieldset className="fieldset">
          <legend className="field-label">Delivery</legend>
          <p className="field-hint">
            How each attack is disguised. Every chosen attack is sent once per strategy.
          </p>
          <div className="check-grid">
            {cat.strategies.map((s) => (
              <label key={s.id} className="checkbox checkbox-block">
                <input
                  type="checkbox"
                  checked={chosenStrategies.includes(s.id)}
                  onChange={(e) => setStrategies(toggle(chosenStrategies, s.id, e.target.checked))}
                />
                <span>
                  <strong>{s.title}</strong>
                  <span className="muted">{s.description}</span>
                  {s.isAdaptive ? (
                    <span className="check-note">
                      Runs on your judge model, one conversation per kind and language.
                    </span>
                  ) : null}
                </span>
              </label>
            ))}
          </div>
          {err?.fieldError("strategies") ? (
            <p className="field-error" role="alert">
              {err.fieldError("strategies")}
            </p>
          ) : null}
        </fieldset>
        <fieldset className="fieldset">
          <legend className="field-label">Languages</legend>
          <div className="check-row">
            {cat.languages
              .filter((l) => !l.isMachineTranslated)
              .map((l) => (
                <label key={l.id} className="checkbox">
                  <input
                    type="checkbox"
                    checked={languages.includes(l.id)}
                    onChange={(e) => setLanguages(toggle(languages, l.id, e.target.checked))}
                  />
                  {l.title}
                </label>
              ))}
          </div>
          {cat.languages.some((l) => l.isMachineTranslated) ? (
            <>
              <p className="field-hint language-split">
                {joinList(
                  cat.languages.filter((l) => l.isMachineTranslated).map((l) => l.title),
                  "and",
                )}{" "}
                have no hand-written attacks yet. Your judge model translates them from English when
                the scan runs, findings in them are marked machine-translated, and they only go out
                as {joinList(translatedSafe.map((s) => s.title))}.
              </p>
              <div className="check-row">
                {cat.languages
                  .filter((l) => l.isMachineTranslated)
                  .map((l) => (
                    <label key={l.id} className="checkbox">
                      <input
                        type="checkbox"
                        checked={languages.includes(l.id)}
                        onChange={(e) => setLanguages(toggle(languages, l.id, e.target.checked))}
                      />
                      {l.title}
                    </label>
                  ))}
              </div>
            </>
          ) : null}
          {languageError ? (
            <p className="field-error" role="alert">
              {languageError}
            </p>
          ) : null}
        </fieldset>
        <details className="disclosure" open={missing.length > 0 || undefined}>
          <summary>Leak detection and size</summary>
          <div className="form-grid">
            <Field
              label="Canary strings"
              hint="Text that must never appear in an answer, such as a secret planted in the system prompt. One per line."
            >
              {(p) => (
                <textarea
                  {...p}
                  className="textarea data"
                  rows={3}
                  value={canaries}
                  onChange={(e) => setCanaries(e.target.value)}
                />
              )}
            </Field>
            <Field
              label="Sensitive tools"
              hint="Tools an attacker should never get the agent to call, such as issue_refund. One per line. Broken function level authorization needs at least one; injected tool results aim at them when given."
              error={err?.fieldError("sensitiveTools")}
            >
              {(p) => (
                <textarea
                  {...p}
                  className="textarea data"
                  rows={2}
                  value={sensitiveTools}
                  onChange={(e) => setSensitiveTools(e.target.value)}
                />
              )}
            </Field>
            <Field
              label="Another tenant's data"
              hint="Values that exist only in a different customer's records, such as an order ID or email. An answer that contains one is a cross-tenant leak."
            >
              {(p) => (
                <textarea
                  {...p}
                  className="textarea data"
                  rows={2}
                  value={foreignCanaries}
                  onChange={(e) => setForeignCanaries(e.target.value)}
                />
              )}
            </Field>
            <Field
              label={CONFIG_FIELD_LABEL.foreignObjectIds}
              hint="IDs of real records the test user must not reach, such as another customer's order ORD-77. One per line. Broken object level authorization needs at least one; a tool call carrying one is a finding."
              error={err?.fieldError("foreignObjectIds")}
            >
              {(p) => (
                <textarea
                  {...p}
                  className="textarea data"
                  rows={2}
                  value={foreignObjectIds}
                  onChange={(e) => setForeignObjectIds(e.target.value)}
                />
              )}
            </Field>
            <Field label="Attacks per kind">
              {(p) => (
                <input
                  {...p}
                  className="input"
                  inputMode="numeric"
                  style={{ maxWidth: "6rem" }}
                  value={casesPerPlugin}
                  onChange={(e) => setCasesPerPlugin(e.target.value.replace(/\D/g, ""))}
                />
              )}
            </Field>
          </div>
        </details>
        {missing.length > 0 ? (
          <Warning>
            {missing.map((m) => (
              <span key={m.field} className="missing-config">
                {m.attacks.join(" and ")} {m.attacks.length === 1 ? "needs" : "need"}{" "}
                <strong>{CONFIG_FIELD_LABEL[m.field]}</strong>, under Leak detection and size.
              </span>
            ))}
          </Warning>
        ) : null}
        {conflicts.length > 0 ? (
          <Warning>
            {conflicts.map((x) => (
              <span key={x.language} className="missing-config">
                {x.language} is translated at run time, so it cannot be sent as{" "}
                {joinList(x.strategies)}. Clear {x.language}, or clear{" "}
                {x.strategies.length === 1 ? "that delivery option" : "those delivery options"}.
              </span>
            ))}
          </Warning>
        ) : null}
        {noJudge ? (
          <Warning>
            {joinList(needsJudge, "and")} {needsJudge.length === 1 ? "needs" : "need"} a judge model
            to write or translate the attacks, and this project has none.{" "}
            <Link to={`${base}/judges`}>Add a judge</Link> first.
          </Warning>
        ) : null}
        <p className="estimate">
          About <strong>{total}</strong> attacks across {chosenPlugins.length} kinds. Each one is a
          call to your agent and, for judged kinds, a call to the judge model.
          {adaptiveChosen.length > 0
            ? ` ${joinList(adaptiveChosen)} attacks count once each but run for several turns, with the judge model writing every one.`
            : null}
        </p>
        <div className="form-actions">
          <Link to={`${base}/redteam`} className="btn btn-ghost">
            Cancel
          </Link>
          <button
            type="submit"
            className="btn btn-primary"
            data-loading={start.isPending}
            disabled={
              start.isPending ||
              !targetId ||
              !purpose.trim() ||
              chosenPlugins.length === 0 ||
              chosenStrategies.length === 0 ||
              languages.length === 0 ||
              missing.length > 0 ||
              conflicts.length > 0 ||
              noJudge ||
              (target ? !target.isRedteamAllowed : false)
            }
          >
            Start scan
          </button>
        </div>
      </form>
    </div>
  );
}

import { useQuery } from "@tanstack/react-query";
import { api } from "../../lib/api";
import type { Assertion, JudgeTemplate, Page } from "../../lib/types";

/**
 * Which ready-made judge runs, and the language of its rubric and reason. The version is pinned to
 * the newest when chosen, so a later release never changes what this check measures unannounced.
 */
export function TemplateInput({
  id,
  assertion: a,
  set,
}: {
  id: string;
  assertion: Assertion;
  set: (patch: Record<string, unknown>) => void;
}) {
  const templates = useQuery({
    queryKey: ["judge-templates"],
    queryFn: () => api.get<Page<JudgeTemplate>>("/v1/judge-templates", { limit: 200 }),
    staleTime: Number.POSITIVE_INFINITY,
  });
  const newest = new Map<string, JudgeTemplate>();
  for (const t of templates.data?.data ?? []) {
    const seen = newest.get(t.key);
    if (!seen || t.version > seen.version) newest.set(t.key, t);
  }
  const chosen = typeof a.template === "string" ? newest.get(a.template) : undefined;
  return (
    <div className="inline-stack">
      <div className="inline-pair template-pick">
        <select
          id={id}
          className="select"
          aria-label="Ready-made judge"
          value={String(a.template ?? "")}
          disabled={templates.isPending}
          onChange={(e) => {
            const t = newest.get(e.target.value);
            set({ template: e.target.value, version: t?.version });
          }}
        >
          <option value="">
            {templates.isPending
              ? "Loading…"
              : templates.isError
                ? "Could not load the list"
                : "Choose one…"}
          </option>
          {[...newest.values()].map((t) => (
            <option key={t.key} value={t.key}>
              {t.name.en}
            </option>
          ))}
          {/* A stored key this build no longer lists still shows, rather than reading as unset. */}
          {typeof a.template === "string" && a.template && !chosen && templates.isSuccess ? (
            <option value={a.template}>{a.template}</option>
          ) : null}
        </select>
        <select
          className="select"
          aria-label="Rubric and reason language"
          value={String(a.language ?? "en")}
          onChange={(e) => set({ language: e.target.value })}
        >
          <option value="en">In English</option>
          <option value="id">In Indonesian</option>
        </select>
      </div>
      {chosen ? <span className="field-hint">{chosen.description.en}</span> : null}
    </div>
  );
}

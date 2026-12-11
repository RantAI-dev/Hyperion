import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useParams } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { PageHead, Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { api } from "../../lib/api";
import { diffLines } from "../../lib/diff";
import { when } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { PromptDetail, PromptVersion } from "../../lib/types";
import { PromptLabels } from "./PromptLabels";

const text = (v: PromptVersion) =>
  typeof v.template === "string"
    ? v.template
    : v.template.map((m) => `[${m.role}]\n${m.content}`).join("\n\n");

export function PromptPage() {
  const projectId = useProjectId();
  const { promptKey } = useParams({ strict: false }) as { promptKey: string };
  const base = `/p/${projectId}`;
  const client = useQueryClient();
  const toast = useToast();
  const [draft, setDraft] = useState<string | null>(null);
  const [note, setNote] = useState("");
  const [compare, setCompare] = useState<number | null>(null);
  const prompt = useQuery({
    queryKey: ["prompt", projectId, promptKey],
    queryFn: () => api.get<PromptDetail>(`/v1/projects/${projectId}/prompts/${promptKey}`),
  });
  useTopbar([
    { label: "Prompts", to: `${base}/prompts` },
    { label: prompt.data?.name ?? "Prompt" },
  ]);
  const refresh = () => {
    client.invalidateQueries({ queryKey: ["prompt", projectId, promptKey] });
    client.invalidateQueries({ queryKey: ["prompts", projectId] });
  };
  const id = prompt.data?.id;
  const save = useMutation({
    mutationFn: (template: string) =>
      api.post<PromptVersion>(`/v1/projects/${projectId}/prompts/${id}/versions`, {
        template,
        note,
      }),
    onSuccess: (v) => {
      refresh();
      toast(`Version ${v.version} saved`);
      setDraft(null);
      setNote("");
    },
  });
  const label = useMutation({
    mutationFn: ({ name, version }: { name: string; version: number }) =>
      api.put(`/v1/projects/${projectId}/prompts/${id}/labels/${name}`, { version }),
    onSuccess: (_, v) => {
      refresh();
      client.invalidateQueries({ queryKey: ["prompt-label-history", projectId, id, v.name] });
      toast(`${v.name} now serves v${v.version}`);
    },
  });

  if (prompt.isPending) return <SkeletonRows rows={10} />;
  if (prompt.isError) return <ErrorCallout error={prompt.error} retry={() => prompt.refetch()} />;
  const p = prompt.data;
  const latest = p.versions[0];
  const labels = p.labels ?? {};
  const labelsOf = (version: number) =>
    Object.entries(labels)
      .filter(([, v]) => v === version)
      .map(([name]) => name);
  const base_ = compare === null ? null : p.versions.find((v) => v.version === compare);

  return (
    <>
      <PageHead
        title={p.name}
        description={
          <>
            <span className="data">{p.key}</span>, {p.versions.length} versions
          </>
        }
        actions={
          latest && draft === null ? (
            <button
              type="button"
              className="btn btn-primary"
              onClick={() => setDraft(text(latest))}
            >
              Edit as new version
            </button>
          ) : null
        }
      />
      {draft !== null ? (
        <Section title={`Version ${(latest?.version ?? 0) + 1}`}>
          <form
            className="form-grid"
            onSubmit={(e) => {
              e.preventDefault();
              save.mutate(draft);
            }}
          >
            {save.error ? <ErrorCallout error={save.error} /> : null}
            <textarea
              className="textarea code"
              aria-label="Template"
              value={draft}
              onChange={(e) => setDraft(e.target.value)}
            />
            <Field label="What changed">
              {(f) => (
                <input
                  {...f}
                  className="input"
                  placeholder="Ask for the order number before promising a refund"
                  value={note}
                  onChange={(e) => setNote(e.target.value)}
                />
              )}
            </Field>
            <div className="form-actions">
              <button type="button" className="btn btn-ghost" onClick={() => setDraft(null)}>
                Discard
              </button>
              <button
                type="submit"
                className="btn btn-primary"
                disabled={save.isPending || draft === (latest ? text(latest) : "")}
                data-loading={save.isPending}
              >
                Save version
              </button>
            </div>
          </form>
        </Section>
      ) : null}
      <div className="split">
        <Section
          title={base_ && latest ? `v${base_.version} → v${latest.version}` : "Current version"}
        >
          {latest ? (
            base_ ? (
              <pre className="code diff">
                {diffLines(text(base_), text(latest))
                  .map((line, n) => ({ ...line, id: `line-${n}` }))
                  .map((line) => (
                    <span key={line.id} className="diff-line" data-kind={line.kind}>
                      {line.kind === "added" ? "+ " : line.kind === "removed" ? "- " : "  "}
                      {line.text}
                      {"\n"}
                    </span>
                  ))}
              </pre>
            ) : (
              <pre className="code">{text(latest)}</pre>
            )
          ) : (
            <p className="faint">No versions yet.</p>
          )}
        </Section>
        <div className="prompt-side">
          <Section title="Labels">
            {label.error ? <ErrorCallout error={label.error} /> : null}
            <PromptLabels
              projectId={projectId}
              promptId={p.id}
              labels={labels}
              isMoving={label.isPending}
              onMove={(name, version) => label.mutate({ name, version })}
            />
          </Section>
          <Section title="Versions">
            <ol className="version-list">
              {p.versions.map((v) => (
                <li key={v.id}>
                  <div className="version-line">
                    <strong>v{v.version}</strong>
                    {labelsOf(v.version).map((l) => (
                      <span
                        key={l}
                        className="tag"
                        data-zone={l === "production" ? "ok" : undefined}
                      >
                        {l}
                      </span>
                    ))}
                    <span className="faint">{when(v.createdAt)}</span>
                  </div>
                  {v.note ? <p className="muted">{v.note}</p> : null}
                  <div className="version-actions">
                    {v.version !== latest?.version ? (
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        aria-pressed={compare === v.version}
                        onClick={() => setCompare(compare === v.version ? null : v.version)}
                      >
                        {compare === v.version ? "Hide changes" : "Compare with latest"}
                      </button>
                    ) : null}
                    {labels.production !== v.version ? (
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        disabled={label.isPending}
                        onClick={() => label.mutate({ name: "production", version: v.version })}
                      >
                        Make production
                      </button>
                    ) : null}
                    <Link
                      className="btn btn-sm btn-ghost"
                      to={`${base}/traces`}
                      search={{ promptKey: p.key, promptVersion: v.version }}
                    >
                      Traces
                    </Link>
                  </div>
                </li>
              ))}
            </ol>
          </Section>
        </div>
      </div>
    </>
  );
}

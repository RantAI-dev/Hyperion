import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { Link, useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Dialog } from "../../components/Dialog";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { PageHead } from "../../components/Page";
import { ApiError, api } from "../../lib/api";
import { ago } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { Prompt } from "../../lib/types";

export function PromptsPage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const navigate = useNavigate();
  const [isCreating, setCreating] = useState(false);
  useTopbar([{ label: "Prompts" }]);
  const prompts = useQuery({
    queryKey: ["prompts", projectId],
    queryFn: () => api.get<{ data: Prompt[] }>(`/v1/projects/${projectId}/prompts`, { limit: 200 }),
  });
  const newButton = (
    <button type="button" className="btn btn-primary" onClick={() => setCreating(true)}>
      New prompt
    </button>
  );
  return (
    <>
      <PageHead
        title="Prompts"
        description="Versioned prompts your agents fetch at runtime by label. Moving the production label is a deploy: it runs the agent's suites like any other change."
        actions={newButton}
      />
      {prompts.isPending ? (
        <SkeletonRows rows={5} />
      ) : prompts.isError ? (
        <ErrorCallout error={prompts.error} retry={() => prompts.refetch()} />
      ) : prompts.data.data.length === 0 ? (
        <Empty title="No prompts yet" action={newButton}>
          Keep prompts here when people other than engineers edit them. Your agent reads one with{" "}
          <code>GET /v1/projects/…/prompts/support-system?label=production</code>.
        </Empty>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Prompt</th>
                <th className="num">Latest</th>
                <th>Labels</th>
                <th>Updated</th>
              </tr>
            </thead>
            <tbody>
              {prompts.data.data.map((p) => (
                <tr
                  key={p.id}
                  data-href
                  onClick={() => navigate({ to: `${base}/prompts/${p.key}` })}
                >
                  <td>
                    <Link to={`${base}/prompts/${p.key}`} className="row-link">
                      {p.name}
                    </Link>
                    <div className="faint data">{p.key}</div>
                  </td>
                  <td className="num">{p.latestVersion ? `v${p.latestVersion}` : "–"}</td>
                  <td>
                    {Object.entries(p.labels ?? {}).map(([label, version]) => (
                      <span key={label} className="tag">
                        {label} v{version}
                      </span>
                    ))}
                  </td>
                  <td className="faint">{ago(p.updatedAt)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {isCreating ? (
        <NewPromptDialog projectId={projectId} onClose={() => setCreating(false)} />
      ) : null}
    </>
  );
}

function NewPromptDialog({ projectId, onClose }: { projectId: string; onClose: () => void }) {
  const navigate = useNavigate();
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [template, setTemplate] = useState("");
  const key = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
  const create = useMutation({
    mutationFn: async () => {
      const prompt = await api.post<Prompt>(`/v1/projects/${projectId}/prompts`, {
        key,
        name,
        description: "",
      });
      await api.post(`/v1/projects/${projectId}/prompts/${prompt.id}/versions`, {
        template,
        note: "First version",
      });
      return prompt;
    },
    onSuccess: (p) => {
      client.invalidateQueries({ queryKey: ["prompts", projectId] });
      navigate({ to: `/p/${projectId}/prompts/${p.key}` });
    },
  });
  const err = create.error instanceof ApiError ? create.error : null;
  return (
    <Dialog
      open
      onClose={onClose}
      title="New prompt"
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="prompt-form"
            className="btn btn-primary"
            disabled={!key || !template.trim() || create.isPending}
            data-loading={create.isPending}
          >
            Create prompt
          </button>
        </>
      }
    >
      <form
        id="prompt-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        {create.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={create.error} />
        ) : null}
        <Field label="Name" hint={key ? `Key: ${key}` : undefined} error={err?.fieldError("key")}>
          {(p) => (
            <input
              {...p}
              className="input"
              placeholder="Support system prompt"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <Field label="Template" hint="Variables in double braces, such as {{ customer_name }}.">
          {(p) => (
            <textarea
              {...p}
              className="textarea code"
              value={template}
              onChange={(e) => setTemplate(e.target.value)}
            />
          )}
        </Field>
      </form>
    </Dialog>
  );
}

import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useNavigate } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { ErrorCallout } from "../../components/Feedback";
import { PageHead } from "../../components/Page";
import { ApiError, api } from "../../lib/api";
import { useProjectId } from "../../lib/hooks";
import type { Target } from "../../lib/types";
import { configFromDraft, emptyDraft, TargetFields } from "./TargetForm";

export function NewAgentPage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const navigate = useNavigate();
  const client = useQueryClient();
  const [draft, setDraft] = useState(emptyDraft);
  const [bodyError, setBodyError] = useState<string>();
  useTopbar([{ label: "Agents", to: `${base}/agents` }, { label: "Add agent" }]);
  const create = useMutation({
    mutationFn: (config: Record<string, unknown>) =>
      api.post<Target>(`/v1/projects/${projectId}/targets`, {
        key: draft.key,
        name: draft.name,
        description: draft.description,
        kind: draft.kind,
        config,
      }),
    onSuccess: (target) => {
      client.invalidateQueries({ queryKey: ["targets", projectId] });
      navigate({ to: `${base}/agents/${target.id}` });
    },
  });
  const err = create.error instanceof ApiError ? create.error : null;
  const errors = {
    name: err?.fieldError("name"),
    key:
      err?.fieldError("key") ??
      (err?.is("conflict") ? "Another agent already uses this key." : undefined),
    url: err?.fieldError("config/url"),
    model: err?.fieldError("config/model"),
    body: bodyError,
  };
  return (
    <div className="form-page">
      <PageHead
        title="Add agent"
        description="Tell Hyperion how to send your agent a message. You can publish versions and attach suites once it exists."
      />
      <form
        onSubmit={(e) => {
          e.preventDefault();
          const { config, bodyError: bad } = configFromDraft(draft);
          setBodyError(bad);
          if (!bad) create.mutate(config);
        }}
        className="form-grid"
      >
        {create.error && !(err && err.fieldErrors.length > 0) && !err?.is("conflict") ? (
          <ErrorCallout error={create.error} />
        ) : null}
        <TargetFields
          draft={draft}
          onChange={setDraft}
          projectId={projectId}
          isNew
          errors={errors}
        />
        <div className="form-actions">
          <button
            type="button"
            className="btn btn-ghost"
            onClick={() => navigate({ to: `${base}/agents` })}
          >
            Cancel
          </button>
          <button
            type="submit"
            className="btn btn-primary"
            data-loading={create.isPending}
            disabled={create.isPending || !draft.name || !draft.key}
          >
            Add agent
          </button>
        </div>
      </form>
    </div>
  );
}

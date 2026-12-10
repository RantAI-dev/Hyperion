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
import type { Dataset } from "../../lib/types";

export function DatasetsPage() {
  const projectId = useProjectId();
  const base = `/p/${projectId}`;
  const navigate = useNavigate();
  const [isCreating, setCreating] = useState(false);
  useTopbar([{ label: "Datasets" }]);
  const datasets = useQuery({
    queryKey: ["datasets", projectId],
    queryFn: () =>
      api.get<{ data: Dataset[] }>(`/v1/projects/${projectId}/datasets`, { limit: 200 }),
  });
  const newButton = (
    <button type="button" className="btn btn-primary" onClick={() => setCreating(true)}>
      New dataset
    </button>
  );
  return (
    <>
      <PageHead
        title="Datasets"
        description="Inputs and reference answers, versioned. Import them from JSONL or CSV, collect them from traces, and turn them into suite cases."
        actions={newButton}
      />
      {datasets.isPending ? (
        <SkeletonRows rows={5} />
      ) : datasets.isError ? (
        <ErrorCallout error={datasets.error} retry={() => datasets.refetch()} />
      ) : datasets.data.data.length === 0 ? (
        <Empty title="No datasets yet" action={newButton}>
          A dataset is useful when the same inputs feed several suites, or when a domain expert
          maintains the reference answers.
        </Empty>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Dataset</th>
                <th className="num">Items</th>
                <th className="num">Version</th>
                <th>Updated</th>
              </tr>
            </thead>
            <tbody>
              {datasets.data.data.map((d) => (
                <tr
                  key={d.id}
                  data-href
                  onClick={() => navigate({ to: `${base}/datasets/${d.id}` })}
                >
                  <td>
                    <Link to={`${base}/datasets/${d.id}`} className="row-link">
                      {d.name}
                    </Link>
                    <div className="faint">{d.description || d.key}</div>
                  </td>
                  <td className="num">{d.itemCount ?? "–"}</td>
                  <td className="num">v{d.version}</td>
                  <td className="faint">{ago(d.updatedAt)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {isCreating ? (
        <NewDatasetDialog projectId={projectId} onClose={() => setCreating(false)} />
      ) : null}
    </>
  );
}

function NewDatasetDialog({ projectId, onClose }: { projectId: string; onClose: () => void }) {
  const navigate = useNavigate();
  const client = useQueryClient();
  const [name, setName] = useState("");
  const [description, setDescription] = useState("");
  const key = name
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-|-$/g, "");
  const create = useMutation({
    mutationFn: () =>
      api.post<Dataset>(`/v1/projects/${projectId}/datasets`, { key, name, description }),
    onSuccess: (d) => {
      client.invalidateQueries({ queryKey: ["datasets", projectId] });
      navigate({ to: `/p/${projectId}/datasets/${d.id}` });
    },
  });
  const err = create.error instanceof ApiError ? create.error : null;
  return (
    <Dialog
      open
      onClose={onClose}
      title="New dataset"
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="dataset-form"
            className="btn btn-primary"
            disabled={!key || create.isPending}
            data-loading={create.isPending}
          >
            Create dataset
          </button>
        </>
      }
    >
      <form
        id="dataset-form"
        className="form-grid"
        onSubmit={(e) => {
          e.preventDefault();
          create.mutate();
        }}
      >
        {create.error && !(err && err.fieldErrors.length > 0) ? (
          <ErrorCallout error={create.error} />
        ) : null}
        <Field
          label="Name"
          hint={key ? `Key: ${key}` : undefined}
          error={err?.fieldError("name") ?? err?.fieldError("key")}
        >
          {(p) => (
            <input
              {...p}
              className="input"
              placeholder="Refund questions, Bahasa Indonesia"
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        <Field label="Description">
          {(p) => (
            <input
              {...p}
              className="input"
              value={description}
              onChange={(e) => setDescription(e.target.value)}
            />
          )}
        </Field>
      </form>
    </Dialog>
  );
}

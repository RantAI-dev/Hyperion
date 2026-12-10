import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useParams } from "@tanstack/react-router";
import { useRef, useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Dialog } from "../../components/Dialog";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { PageHead } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { api } from "../../lib/api";
import { truncate } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { Assertion, DatasetDetail, DatasetItem, Suite } from "../../lib/types";
import { AssertionEditor } from "../suites";

function inputText(item: DatasetItem): string {
  if (typeof item.input === "string") return item.input;
  return item.input.map((m) => `${m.role}: ${m.content}`).join("\n");
}

export function DatasetPage() {
  const projectId = useProjectId();
  const { datasetId } = useParams({ strict: false }) as { datasetId: string };
  const base = `/p/${projectId}`;
  const client = useQueryClient();
  const toast = useToast();
  const file = useRef<HTMLInputElement>(null);
  const [isConverting, setConverting] = useState(false);
  const path = `/v1/projects/${projectId}/datasets/${datasetId}`;
  const dataset = useQuery({
    queryKey: ["dataset", datasetId],
    queryFn: () => api.get<DatasetDetail>(path),
  });
  useTopbar([
    { label: "Datasets", to: `${base}/datasets` },
    { label: dataset.data?.name ?? "Dataset" },
  ]);
  const refresh = () => {
    client.invalidateQueries({ queryKey: ["dataset", datasetId] });
    client.invalidateQueries({ queryKey: ["datasets", projectId] });
  };
  const upload = useMutation({
    mutationFn: async (f: File) =>
      api.post<{ imported: number }>(`${path}/import`, await f.text(), {
        headers: {
          "Content-Type": f.name.toLowerCase().endsWith(".csv")
            ? "text/csv"
            : "application/x-ndjson",
        },
      }),
    onSuccess: (r) => {
      refresh();
      toast(`${r.imported} items imported`);
    },
  });
  const remove = useMutation({
    mutationFn: (itemId: string) => api.del(`${path}/items/${itemId}`),
    onSuccess: () => {
      refresh();
      toast("Item removed");
    },
  });

  if (dataset.isPending) return <SkeletonRows rows={8} />;
  if (dataset.isError)
    return <ErrorCallout error={dataset.error} retry={() => dataset.refetch()} />;
  const d = dataset.data;
  return (
    <>
      <PageHead
        title={d.name}
        description={`${d.items.length} items, version ${d.version}. ${d.description}`}
        actions={
          <>
            <input
              ref={file}
              type="file"
              accept=".jsonl,.csv,application/jsonl,text/csv"
              className="visually-hidden"
              aria-label="Choose a JSONL or CSV file"
              onChange={(e) => {
                const f = e.target.files?.[0];
                if (f) upload.mutate(f);
                e.target.value = "";
              }}
            />
            <button
              type="button"
              className="btn"
              data-loading={upload.isPending}
              disabled={upload.isPending}
              onClick={() => file.current?.click()}
            >
              Import file
            </button>
            <a className="btn" href={`${path}/export.jsonl`} download={`${d.key}.jsonl`}>
              Export JSONL
            </a>
            <button
              type="button"
              className="btn btn-primary"
              disabled={d.items.length === 0}
              onClick={() => setConverting(true)}
            >
              Add to a suite
            </button>
          </>
        }
      />
      {upload.error ? <ErrorCallout error={upload.error} /> : null}
      {remove.error ? <ErrorCallout error={remove.error} /> : null}
      {d.items.length === 0 ? (
        <Empty title="This dataset is empty">
          Import a JSONL file with one <code>{'{"input": …, "expected": …}'}</code> object per line,
          or a CSV with <code>input</code> and <code>expected</code> columns.
        </Empty>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Input</th>
                <th>Expected</th>
                <th>
                  <span className="visually-hidden">Action</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {d.items.map((item) => (
                <tr key={item.id}>
                  <td>{truncate(inputText(item), 160)}</td>
                  <td className="muted">
                    {truncate(item.expected, 160) || <span className="faint">None</span>}
                  </td>
                  <td className="num">
                    <button
                      type="button"
                      className="btn btn-sm btn-ghost btn-danger"
                      disabled={remove.isPending}
                      onClick={() => remove.mutate(item.id)}
                    >
                      Remove
                    </button>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {isConverting ? (
        <ToSuiteDialog projectId={projectId} dataset={d} onClose={() => setConverting(false)} />
      ) : null}
    </>
  );
}

function ToSuiteDialog({
  projectId,
  dataset,
  onClose,
}: {
  projectId: string;
  dataset: DatasetDetail;
  onClose: () => void;
}) {
  const navigate = useNavigate();
  const [suiteId, setSuiteId] = useState("");
  const [checks, setChecks] = useState<Assertion[]>([{ type: "factuality_vs_expected" }]);
  const suites = useQuery({
    queryKey: ["suites", projectId, "editable"],
    queryFn: () => api.get<{ data: Suite[] }>(`/v1/projects/${projectId}/suites`, { limit: 200 }),
  });
  const convert = useMutation({
    mutationFn: () =>
      api.post<{ created: number }>(`/v1/projects/${projectId}/datasets/${dataset.id}/to-suite`, {
        suiteId,
        assert: checks,
      }),
    onSuccess: () => navigate({ to: `/p/${projectId}/suites/${suiteId}` }),
  });
  return (
    <Dialog
      open
      onClose={onClose}
      title={`Add ${dataset.items.length} items to a suite`}
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="button"
            className="btn btn-primary"
            disabled={!suiteId || convert.isPending}
            data-loading={convert.isPending}
            onClick={() => convert.mutate()}
          >
            Add cases
          </button>
        </>
      }
    >
      <div className="form-grid">
        {convert.error ? <ErrorCallout error={convert.error} /> : null}
        <Field label="Suite">
          {(p) => (
            <select
              {...p}
              className="select"
              value={suiteId}
              onChange={(e) => setSuiteId(e.target.value)}
            >
              <option value="">Choose a suite</option>
              {(suites.data?.data ?? [])
                .filter((s) => s.level !== "platform")
                .map((s) => (
                  <option key={s.id} value={s.id}>
                    {s.name}
                  </option>
                ))}
            </select>
          )}
        </Field>
        <div className="field">
          <span className="field-label">Checks on every new case</span>
          <AssertionEditor value={checks} onChange={setChecks} />
        </div>
      </div>
    </Dialog>
  );
}

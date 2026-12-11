import { useInfiniteQuery, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useNavigate, useParams } from "@tanstack/react-router";
import { CircleAlert } from "lucide-react";
import { useRef, useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Dialog } from "../../components/Dialog";
import { Empty, ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { LoadMore } from "../../components/LoadMore";
import { PageHead } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { api } from "../../lib/api";
import { count, truncate } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { Assertion, DatasetDetail, DatasetItem, Suite } from "../../lib/types";
import { AssertionEditor } from "../suites";
import { importLineErrors } from "./importErrors";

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
  // The detail endpoint pages its items: each page repeats the dataset and carries 500 items.
  const dataset = useInfiniteQuery({
    queryKey: ["dataset", datasetId],
    queryFn: ({ pageParam }) =>
      api.get<DatasetDetail>(path, pageParam ? { cursor: pageParam } : undefined),
    initialPageParam: null as string | null,
    getNextPageParam: (last) => last.nextCursor,
  });
  const first = dataset.data?.pages[0];
  useTopbar([{ label: "Datasets", to: `${base}/datasets` }, { label: first?.name ?? "Dataset" }]);
  const refresh = () => {
    client.invalidateQueries({ queryKey: ["dataset", datasetId] });
    client.invalidateQueries({ queryKey: ["datasets", projectId] });
  };
  const upload = useMutation({
    mutationFn: async (f: File) =>
      api.post<{ data: DatasetItem[] }>(`${path}/import`, await f.text(), {
        headers: {
          "Content-Type": f.name.toLowerCase().endsWith(".csv")
            ? "text/csv"
            : "application/x-ndjson",
        },
      }),
    onSuccess: (r) => {
      refresh();
      toast(`${count(r.data.length)} ${r.data.length === 1 ? "item" : "items"} imported`);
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
  const pages = dataset.data.pages;
  const d = pages[0];
  if (!d) return null;
  const items = pages.flatMap((p) => p.items);
  const total = d.itemCount ?? items.length;
  return (
    <>
      <PageHead
        title={d.name}
        description={`${count(total)} ${total === 1 ? "item" : "items"}, version ${d.version}. ${d.description}`}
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
              disabled={total === 0}
              onClick={() => setConverting(true)}
            >
              Add to a suite
            </button>
          </>
        }
      />
      {upload.error ? <ImportError error={upload.error} /> : null}
      {remove.error ? <ErrorCallout error={remove.error} /> : null}
      {total === 0 ? (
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
              {items.map((item) => (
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
          <LoadMore
            hasNext={dataset.hasNextPage}
            isLoading={dataset.isFetchingNextPage}
            onClick={() => dataset.fetchNextPage()}
          />
        </div>
      )}
      {isConverting ? (
        <ToSuiteDialog
          projectId={projectId}
          dataset={d}
          total={total}
          onClose={() => setConverting(false)}
        />
      ) : null}
    </>
  );
}

function ToSuiteDialog({
  projectId,
  dataset,
  total,
  onClose,
}: {
  projectId: string;
  dataset: DatasetDetail;
  total: number;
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
      title={`Add ${count(total)} ${total === 1 ? "item" : "items"} to a suite`}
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

/** Most files fail on a handful of lines; past this many the rest are counted, not listed. */
const SHOWN_LINES = 12;

/** A rejected import names its lines, so the person can fix the file and import it again. */
function ImportError({ error }: { error: unknown }) {
  const lines = importLineErrors(error);
  if (lines.length === 0) return <ErrorCallout error={error} />;
  const hidden = lines.length - SHOWN_LINES;
  return (
    <div className="callout" data-tone="error" role="alert">
      <CircleAlert size={16} />
      <div>
        <p>
          Nothing was imported. Fix {lines.length === 1 ? "this line" : "these lines"} and import
          the file again.
        </p>
        <ul className="callout-list">
          {lines.slice(0, SHOWN_LINES).map((l) => (
            <li key={l.line}>
              Line {l.line}: {l.message}
            </li>
          ))}
        </ul>
        {hidden > 0 ? (
          <p className="faint">
            And {hidden} more {hidden === 1 ? "line" : "lines"}.
          </p>
        ) : null}
      </div>
    </div>
  );
}

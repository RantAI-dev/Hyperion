import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Mark } from "../../components/Mark";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { ago, when } from "../../lib/format";
import type { TraceExportDestination, TraceExportTestResult } from "../../lib/types";
import { location, PROVIDERS, storageOf } from "./storage";
import { TraceExportDialog } from "./TraceExportDialog";

const SCHEDULE_LABEL = { hourly: "Every hour", daily: "Every day" } as const;

/** The buckets a project's traces and spans are copied to, and how far each copy has got. */
export function TraceExports({ projectId, canManage }: { projectId: string; canManage: boolean }) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/projects/${projectId}/trace-exports`;
  const key = ["trace-exports", projectId];
  const [editing, setEditing] = useState<TraceExportDestination | "new" | null>(null);
  const destinations = useQuery({
    queryKey: key,
    queryFn: () => api.get<{ data: TraceExportDestination[] }>(path),
  });
  const test = useMutation({
    mutationFn: (d: TraceExportDestination) =>
      api.post<TraceExportTestResult>(`${path}/${d.id}/test`),
    onSuccess: (_, d) => toast(`Wrote and removed a test file in ${location(d)}`),
    onError: (e) =>
      toast(e instanceof ApiError ? e.message : "The test write could not be sent.", "error"),
  });
  const remove = useMutation({
    mutationFn: (d: TraceExportDestination) => api.del(`${path}/${d.id}`),
    onSuccess: (_, d) => {
      client.invalidateQueries({ queryKey: key });
      toast(`Stopped exporting to ${location(d)}`);
    },
  });
  return (
    <Section
      title="Trace export"
      description="Copies this project's traces and spans to a bucket you own, as gzip JSON Lines with the same fields as the API. Each hour or day is written once it has ended, so the bucket stays complete even while the server is down for a while."
      actions={
        canManage ? (
          <button type="button" className="btn btn-primary" onClick={() => setEditing("new")}>
            Add bucket
          </button>
        ) : null
      }
    >
      {destinations.isPending ? (
        <SkeletonRows rows={2} />
      ) : destinations.isError ? (
        <ErrorCallout error={destinations.error} retry={() => destinations.refetch()} />
      ) : destinations.data.data.length === 0 ? (
        <p className="faint">
          Nothing is exported yet.{" "}
          {canManage
            ? "Add a bucket on Amazon S3, Cloudflare R2, Google Cloud Storage or MinIO to keep your own copy for analysis or longer retention."
            : "An owner or admin can add a bucket."}
        </p>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Bucket</th>
                <th>Schedule</th>
                <th>Last export</th>
                {canManage ? (
                  <th>
                    <span className="visually-hidden">Actions</span>
                  </th>
                ) : null}
              </tr>
            </thead>
            <tbody>
              {destinations.data.data.map((d) => (
                <tr key={d.id}>
                  <td>
                    <div className="export-name">
                      <span className="data">{location(d)}</span>
                      <span className="faint">
                        {providerName(d)}, key {d.credentialHint}
                      </span>
                    </div>
                  </td>
                  <td>
                    <div className="export-name">
                      {d.isEnabled ? (
                        <span>{SCHEDULE_LABEL[d.schedule]}</span>
                      ) : (
                        <Mark tone="idle">Paused</Mark>
                      )}
                      <span className="faint">
                        Exported up to <time dateTime={d.watermark}>{when(d.watermark)}</time>
                      </span>
                    </div>
                  </td>
                  <td>
                    <LastExport destination={d} />
                  </td>
                  {canManage ? (
                    <td className="num">
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        data-loading={test.isPending && test.variables?.id === d.id}
                        disabled={test.isPending}
                        onClick={() => test.mutate(d)}
                      >
                        Test write
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        onClick={() => setEditing(d)}
                      >
                        Edit
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost btn-danger"
                        disabled={remove.isPending}
                        onClick={() => {
                          if (
                            window.confirm(
                              `Stop exporting to ${location(d)}? Files already written stay in the bucket.`,
                            )
                          )
                            remove.mutate(d);
                        }}
                      >
                        Remove
                      </button>
                    </td>
                  ) : null}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      )}
      {remove.error ? <ErrorCallout error={remove.error} /> : null}
      {editing ? (
        <TraceExportDialog
          projectId={projectId}
          destination={editing === "new" ? undefined : editing}
          onClose={() => setEditing(null)}
        />
      ) : null}
    </Section>
  );
}

function providerName(d: TraceExportDestination): string {
  const storage = storageOf(d);
  if (storage.provider === "other") return d.endpoint.replace(/^https?:\/\//, "");
  const name = PROVIDERS.find(([id]) => id === storage.provider)?.[1] ?? "";
  return storage.provider === "aws" ? `${name}, ${d.region}` : name;
}

function LastExport({ destination }: { destination: TraceExportDestination }) {
  if (destination.lastError)
    return (
      <div className="export-state">
        <Mark tone="fail">Failed</Mark>
        <span className="faint">{destination.lastError}</span>
      </div>
    );
  if (!destination.lastExportedAt)
    return <span className="faint">Waiting for the first window to end</span>;
  return (
    <Mark tone="pass">
      Exported <time dateTime={destination.lastExportedAt}>{ago(destination.lastExportedAt)}</time>
    </Mark>
  );
}

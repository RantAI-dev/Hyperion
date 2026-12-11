import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { ErrorCallout, SkeletonRows } from "../../components/Feedback";
import { Mark } from "../../components/Mark";
import { Section } from "../../components/Page";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import { ago } from "../../lib/format";
import type { AlertChannel, AlertChannelTest } from "../../lib/types";
import { AlertChannelDialog } from "./AlertChannelDialog";
import { eventsSentence, KIND_LABEL } from "./events";

/** Slack channels and PagerDuty services that alerts go to, with how the last delivery went. */
export function AlertChannels({ projectId, canManage }: { projectId: string; canManage: boolean }) {
  const client = useQueryClient();
  const toast = useToast();
  const path = `/v1/projects/${projectId}/alert-channels`;
  const key = ["alert-channels", projectId];
  const [editing, setEditing] = useState<AlertChannel | "new" | null>(null);
  const channels = useQuery({
    queryKey: key,
    queryFn: () => api.get<{ data: AlertChannel[] }>(path),
  });
  const test = useMutation({
    mutationFn: (c: AlertChannel) => api.post<AlertChannelTest>(`${path}/${c.id}/test`),
    onSuccess: (result, c) =>
      result.isAccepted
        ? toast(`Test sent to ${c.name}`)
        : toast(`${KIND_LABEL[c.kind]} refused the test (HTTP ${result.statusCode})`, "error"),
    onError: (e) =>
      toast(e instanceof ApiError ? e.message : "The test could not be sent.", "error"),
  });
  const remove = useMutation({
    mutationFn: (c: AlertChannel) => api.del(`${path}/${c.id}`),
    onSuccess: (_, c) => {
      client.invalidateQueries({ queryKey: key });
      toast(`${c.name} removed`);
    },
  });
  return (
    <Section
      title="Slack and PagerDuty"
      description="Post alerts to a Slack channel, or page whoever is on call. A missed objective opens a PagerDuty incident and its recovery resolves it."
      actions={
        canManage ? (
          <button type="button" className="btn btn-primary" onClick={() => setEditing("new")}>
            Add channel
          </button>
        ) : null
      }
    >
      {channels.isPending ? (
        <SkeletonRows rows={2} />
      ) : channels.isError ? (
        <ErrorCallout error={channels.error} retry={() => channels.refetch()} />
      ) : channels.data.data.length === 0 ? (
        <p className="faint">
          No channels yet.{" "}
          {canManage
            ? "Add one so a missed objective reaches people without anyone watching this page."
            : "An owner or admin can add one."}
        </p>
      ) : (
        <div className="table-wrap">
          <table className="table">
            <thead>
              <tr>
                <th>Channel</th>
                <th>Sends</th>
                <th>Last delivery</th>
                {canManage ? (
                  <th>
                    <span className="visually-hidden">Actions</span>
                  </th>
                ) : null}
              </tr>
            </thead>
            <tbody>
              {channels.data.data.map((c) => (
                <tr key={c.id}>
                  <td>
                    <div className="channel-name">
                      <span>{c.name}</span>
                      <span className="faint">
                        {KIND_LABEL[c.kind]}
                        {c.region === "eu" ? " EU" : ""}, <span className="data">{c.hint}</span>
                      </span>
                    </div>
                  </td>
                  <td className="muted">
                    {c.isEnabled ? eventsSentence(c.eventTypes) : <Mark tone="idle">Paused</Mark>}
                  </td>
                  <td>
                    <Delivery channel={c} />
                  </td>
                  {canManage ? (
                    <td className="num">
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        data-loading={test.isPending && test.variables?.id === c.id}
                        disabled={test.isPending}
                        onClick={() => test.mutate(c)}
                      >
                        Send test
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost"
                        onClick={() => setEditing(c)}
                      >
                        Edit
                      </button>
                      <button
                        type="button"
                        className="btn btn-sm btn-ghost btn-danger"
                        disabled={remove.isPending}
                        onClick={() => {
                          if (window.confirm(`Stop sending alerts to ${c.name}?`)) remove.mutate(c);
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
        <AlertChannelDialog
          projectId={projectId}
          channel={editing === "new" ? undefined : editing}
          onClose={() => setEditing(null)}
        />
      ) : null}
    </Section>
  );
}

function Delivery({ channel }: { channel: AlertChannel }) {
  if (!channel.lastDeliveryAt) return <span className="faint">Nothing sent yet</span>;
  const at = <time dateTime={channel.lastDeliveryAt}>{ago(channel.lastDeliveryAt)}</time>;
  return channel.lastDeliveryStatus === "failed" ? (
    <div className="channel-delivery">
      <Mark tone="fail">Failed {at}</Mark>
      {channel.lastDeliveryError ? (
        <span className="faint">{channel.lastDeliveryError}</span>
      ) : null}
    </div>
  ) : (
    <Mark tone="pass">Delivered {at}</Mark>
  );
}

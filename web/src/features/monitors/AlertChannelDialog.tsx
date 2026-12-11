import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { AlertChannel, AlertChannelEvent } from "../../lib/types";
import {
  type ChannelKind,
  defaultEvents,
  EVENTS,
  eventsAllowed,
  eventsFor,
  KIND_LABEL,
} from "./events";

const KINDS: [ChannelKind, string][] = [
  ["slack", "Posts a message to one channel, for every event you choose."],
  ["pagerduty", "Opens an incident when an objective is missed and resolves it on recovery."],
];

/** Adds a Slack or PagerDuty channel, or edits one; the stored destination is never shown. */
export function AlertChannelDialog({
  projectId,
  channel,
  onClose,
}: {
  projectId: string;
  /** The channel to edit; absent to add one. */
  channel?: AlertChannel | undefined;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const isEdit = channel !== undefined;
  const [kind, setKind] = useState<ChannelKind>(channel?.kind ?? "slack");
  const [name, setName] = useState(channel?.name ?? "");
  const [url, setUrl] = useState("");
  const [routingKey, setRoutingKey] = useState("");
  const [region, setRegion] = useState<"us" | "eu">(channel?.region ?? "us");
  const [events, setEvents] = useState<AlertChannelEvent[]>(
    channel?.eventTypes ?? defaultEvents("slack"),
  );
  const [isEnabled, setIsEnabled] = useState(channel?.isEnabled ?? true);

  const chooseKind = (next: ChannelKind) => {
    setKind(next);
    // Keep what still applies; a draft that keeps nothing starts from the new kind's defaults.
    setEvents((current) => {
      const kept = eventsAllowed(next, current);
      return kept.length > 0 ? kept : defaultEvents(next);
    });
  };

  const save = useMutation({
    mutationFn: () => {
      const destination =
        kind === "slack"
          ? url.trim()
            ? { url: url.trim() }
            : {}
          : {
              region,
              ...(routingKey.trim() ? { routingKey: routingKey.trim() } : {}),
            };
      const body = { name: name.trim(), eventTypes: events, isEnabled, ...destination };
      const base = `/v1/projects/${projectId}/alert-channels`;
      return isEdit
        ? api.patch<AlertChannel>(`${base}/${channel.id}`, body)
        : api.post<AlertChannel>(base, { kind, ...body });
    },
    onSuccess: (saved) => {
      client.invalidateQueries({ queryKey: ["alert-channels", projectId] });
      toast(isEdit ? `${saved.name} saved` : `${saved.name} added`);
      onClose();
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;
  const inline = ["kind", "name", "url", "routingKey", "region", "eventTypes", "isEnabled"];
  const isInlineOnly =
    err !== null &&
    err.fieldErrors.length > 0 &&
    err.fieldErrors.every((e) => inline.includes(e.field.replace(/^\//, "").split("/")[0] ?? ""));
  const eventsError = err?.fieldErrors.find((e) => e.field.startsWith("/eventTypes"))?.message;
  const hasDestination =
    isEdit || (kind === "slack" ? url.trim() !== "" : routingKey.trim() !== "");
  const canSave = name.trim() !== "" && events.length > 0 && hasDestination;

  return (
    <Dialog
      open
      onClose={onClose}
      title={isEdit ? `Edit ${channel.name}` : "Add a Slack or PagerDuty channel"}
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="alert-channel-form"
            className="btn btn-primary"
            data-loading={save.isPending}
            disabled={save.isPending || !canSave}
          >
            {isEdit ? "Save channel" : "Add channel"}
          </button>
        </>
      }
    >
      <form
        id="alert-channel-form"
        className="form-grid"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          if (canSave) save.mutate();
        }}
      >
        {save.error && !isInlineOnly ? <ErrorCallout error={save.error} /> : null}
        {isEdit ? null : (
          <fieldset className="choice choice-row">
            <legend className="field-label">Send to</legend>
            {KINDS.map(([id, detail]) => (
              <label key={id} className="choice-option" data-checked={kind === id}>
                <input
                  type="radio"
                  name="alert-channel-kind"
                  checked={kind === id}
                  onChange={() => chooseKind(id)}
                />
                <span>
                  <strong>{KIND_LABEL[id]}</strong>
                  <span className="muted">{detail}</span>
                </span>
              </label>
            ))}
          </fieldset>
        )}
        <Field label="Name" error={err?.fieldError("name")}>
          {(p) => (
            <input
              {...p}
              className="input"
              placeholder={kind === "slack" ? "#agent-alerts" : "Agent on-call"}
              value={name}
              onChange={(e) => setName(e.target.value)}
            />
          )}
        </Field>
        {kind === "slack" ? (
          <Field
            label="Incoming webhook URL"
            hint={
              isEdit
                ? `Stored encrypted (${channel.hint}). Leave empty to keep it.`
                : "In Slack, add the Incoming Webhooks app to the channel and copy its URL. It starts with https://hooks.slack.com/."
            }
            error={err?.fieldError("url")}
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                type="url"
                inputMode="url"
                autoComplete="off"
                spellCheck={false}
                placeholder={isEdit ? "Unchanged" : "https://hooks.slack.com/services/…"}
                value={url}
                onChange={(e) => setUrl(e.target.value)}
              />
            )}
          </Field>
        ) : (
          <div className="form-row">
            <Field
              label="Integration key"
              hint={
                isEdit
                  ? `Stored encrypted (ends ${channel.hint}). Leave empty to keep it.`
                  : "From an Events API v2 integration on the PagerDuty service. 32 characters."
              }
              error={err?.fieldError("routingKey")}
            >
              {(p) => (
                <input
                  {...p}
                  className="input data"
                  type="password"
                  autoComplete="new-password"
                  spellCheck={false}
                  placeholder={isEdit ? "Unchanged" : ""}
                  value={routingKey}
                  onChange={(e) => setRoutingKey(e.target.value)}
                />
              )}
            </Field>
            <Field
              label="Account region"
              hint="EU for accounts at eu.pagerduty.com."
              error={err?.fieldError("region")}
            >
              {(p) => (
                <select
                  {...p}
                  className="select"
                  value={region}
                  onChange={(e) => setRegion(e.target.value as "us" | "eu")}
                >
                  <option value="us">US</option>
                  <option value="eu">EU</option>
                </select>
              )}
            </Field>
          </div>
        )}
        <fieldset className="fieldset">
          <legend className="field-label">Send when</legend>
          {eventsFor(kind).map(([id, label]) => (
            <label key={id} className="checkbox">
              <input
                type="checkbox"
                checked={events.includes(id)}
                onChange={(e) =>
                  setEvents((x) => (e.target.checked ? [...x, id] : x.filter((v) => v !== id)))
                }
              />
              {label}
            </label>
          ))}
          {kind === "pagerduty" && eventsFor(kind).length < EVENTS.length ? (
            <p className="field-hint">
              Finished runs and feedback are not incidents, so they go to Slack or a webhook. Only
              high and critical red-team findings page.
            </p>
          ) : null}
          {eventsError ? <span className="field-error">{eventsError}</span> : null}
          {events.length === 0 ? (
            <span className="field-hint">Choose at least one event.</span>
          ) : null}
        </fieldset>
        <label className="checkbox">
          <input
            type="checkbox"
            checked={isEnabled}
            onChange={(e) => setIsEnabled(e.target.checked)}
          />
          Send to this channel
        </label>
      </form>
    </Dialog>
  );
}

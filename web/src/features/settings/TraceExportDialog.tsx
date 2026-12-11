import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Dialog } from "../../components/Dialog";
import { ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { useToast } from "../../components/Toast";
import { ApiError, api } from "../../lib/api";
import type { TraceExportDestination, TraceExportSchedule } from "../../lib/types";
import {
  EMPTY_STORAGE,
  location,
  PROVIDERS,
  resolveStorage,
  type StorageDraft,
  type StorageProvider,
  storageComplete,
  storageOf,
  switchProvider,
} from "./storage";

const SCHEDULES: [TraceExportSchedule, string, string][] = [
  ["hourly", "Every hour", "One file per hour, written shortly after the hour ends."],
  ["daily", "Every day", "One file per day, written after midnight UTC."],
];

const PAIR_MESSAGE = "Enter both keys, or leave both empty to keep the stored pair.";

/** Adds a bucket to export traces to, or edits one; the stored keys are never shown. */
export function TraceExportDialog({
  projectId,
  destination,
  onClose,
}: {
  projectId: string;
  /** The destination to edit; absent to add one. */
  destination?: TraceExportDestination | undefined;
  onClose: () => void;
}) {
  const client = useQueryClient();
  const toast = useToast();
  const isEdit = destination !== undefined;
  const [storage, setStorage] = useState<StorageDraft>(
    destination ? storageOf(destination) : EMPTY_STORAGE,
  );
  const [bucket, setBucket] = useState(destination?.bucket ?? "");
  const [prefix, setPrefix] = useState(destination?.prefix ?? "");
  const [accessKeyId, setAccessKeyId] = useState("");
  const [secretAccessKey, setSecretAccessKey] = useState("");
  const [schedule, setSchedule] = useState<TraceExportSchedule>(destination?.schedule ?? "hourly");
  const [isEnabled, setIsEnabled] = useState(destination?.isEnabled ?? true);
  const patchStorage = (next: Partial<StorageDraft>) => setStorage((s) => ({ ...s, ...next }));

  const hasAccess = accessKeyId.trim() !== "";
  const hasSecret = secretAccessKey !== "";
  // A new bucket needs both keys; an edit sends both or neither, as the API requires.
  const keysOk = isEdit ? hasAccess === hasSecret : hasAccess && hasSecret;
  const canSave = storageComplete(storage) && bucket.trim() !== "" && keysOk;

  const save = useMutation({
    mutationFn: () => {
      const body = {
        ...resolveStorage(storage),
        bucket: bucket.trim(),
        prefix: prefix.trim(),
        schedule,
        isEnabled,
        ...(hasAccess && hasSecret ? { accessKeyId: accessKeyId.trim(), secretAccessKey } : {}),
      };
      const base = `/v1/projects/${projectId}/trace-exports`;
      return isEdit
        ? api.patch<TraceExportDestination>(`${base}/${destination.id}`, body)
        : api.post<TraceExportDestination>(base, body);
    },
    onSuccess: (saved) => {
      client.invalidateQueries({ queryKey: ["trace-exports", projectId] });
      toast(isEdit ? `Saved ${location(saved)}` : `Exporting to ${location(saved)}`);
      onClose();
    },
  });
  const err = save.error instanceof ApiError ? save.error : null;
  // The server checks the derived endpoint and region; show those under the field that made them.
  const endpointError = err?.fieldError("endpoint");
  const regionError = err?.fieldError("region");
  const inline = [
    "endpoint",
    "region",
    "bucket",
    "prefix",
    "accessKeyId",
    "secretAccessKey",
    "pathStyle",
    "schedule",
  ];
  const isInlineOnly =
    err !== null &&
    err.fieldErrors.length > 0 &&
    err.fieldErrors.every((e) => inline.includes(e.field.replace(/^\//, "")));
  // Said live, on the key still missing, so a disabled Save always has its reason on screen.
  const pairError = isEdit && !keysOk ? PAIR_MESSAGE : undefined;

  return (
    <Dialog
      open
      onClose={onClose}
      title={isEdit ? `Edit ${location(destination)}` : "Export traces to a bucket"}
      footer={
        <>
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            Cancel
          </button>
          <button
            type="submit"
            form="trace-export-form"
            className="btn btn-primary"
            data-loading={save.isPending}
            disabled={save.isPending || !canSave}
          >
            {isEdit ? "Save bucket" : "Start exporting"}
          </button>
        </>
      }
    >
      <form
        id="trace-export-form"
        className="form-grid"
        noValidate
        onSubmit={(e) => {
          e.preventDefault();
          if (canSave) save.mutate();
        }}
      >
        {save.error && !isInlineOnly ? <ErrorCallout error={save.error} /> : null}
        <Field label="Storage">
          {(p) => (
            <select
              {...p}
              className="select"
              value={storage.provider}
              onChange={(e) =>
                setStorage((s) => switchProvider(s, e.target.value as StorageProvider))
              }
            >
              {PROVIDERS.map(([id, label]) => (
                <option key={id} value={id}>
                  {label}
                </option>
              ))}
            </select>
          )}
        </Field>
        {storage.provider === "aws" ? (
          <Field
            label="Region"
            hint="Where the bucket lives, as the S3 console shows it."
            error={regionError ?? endpointError}
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                autoComplete="off"
                spellCheck={false}
                placeholder="ap-southeast-3"
                value={storage.region}
                onChange={(e) => patchStorage({ region: e.target.value })}
              />
            )}
          </Field>
        ) : null}
        {storage.provider === "r2" ? (
          <Field
            label="Account ID"
            hint="On the R2 overview page of the Cloudflare dashboard."
            error={endpointError}
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                autoComplete="off"
                spellCheck={false}
                value={storage.account}
                onChange={(e) => patchStorage({ account: e.target.value })}
              />
            )}
          </Field>
        ) : null}
        {storage.provider === "gcs" ? (
          <p className="field-hint">
            Writes through Cloud Storage's XML API. Create an HMAC key for a service account under
            Cloud Storage settings, Interoperability, and use it below.
          </p>
        ) : null}
        {storage.provider === "other" ? (
          <>
            <div className="form-row">
              <Field
                label="Endpoint"
                hint="Scheme and host only. http:// works only when this server allows private networks."
                error={endpointError}
              >
                {(p) => (
                  <input
                    {...p}
                    className="input data"
                    type="url"
                    inputMode="url"
                    autoComplete="off"
                    spellCheck={false}
                    placeholder="https://minio.example.com"
                    value={storage.endpoint}
                    onChange={(e) => patchStorage({ endpoint: e.target.value })}
                  />
                )}
              </Field>
              <Field label="Region" error={regionError}>
                {(p) => (
                  <input
                    {...p}
                    className="input data"
                    autoComplete="off"
                    spellCheck={false}
                    placeholder="us-east-1"
                    value={storage.region}
                    onChange={(e) => patchStorage({ region: e.target.value })}
                  />
                )}
              </Field>
            </div>
            <label className="checkbox">
              <input
                type="checkbox"
                checked={storage.pathStyle}
                onChange={(e) => patchStorage({ pathStyle: e.target.checked })}
              />
              Bucket name in the path, as MinIO and most self-hosted services expect
            </label>
          </>
        ) : null}
        <div className="form-row">
          <Field label="Bucket" error={err?.fieldError("bucket")}>
            {(p) => (
              <input
                {...p}
                className="input data"
                autoComplete="off"
                spellCheck={false}
                value={bucket}
                onChange={(e) => setBucket(e.target.value)}
              />
            )}
          </Field>
          <Field
            label="Folder"
            hint="Optional. Files go under traces/ and spans/ inside it."
            error={err?.fieldError("prefix")}
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                autoComplete="off"
                spellCheck={false}
                placeholder="hyperion/production"
                value={prefix}
                onChange={(e) => setPrefix(e.target.value)}
              />
            )}
          </Field>
        </div>
        <div className="form-row">
          <Field
            label="Access key ID"
            hint={
              isEdit
                ? `Stored encrypted (${destination.credentialHint}). Leave both keys empty to keep them.`
                : undefined
            }
            error={
              err?.fieldError("accessKeyId") ?? (pairError && !hasAccess ? pairError : undefined)
            }
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                autoComplete="off"
                spellCheck={false}
                placeholder={isEdit ? "Unchanged" : ""}
                value={accessKeyId}
                onChange={(e) => setAccessKeyId(e.target.value)}
              />
            )}
          </Field>
          <Field
            label="Secret access key"
            error={
              err?.fieldError("secretAccessKey") ??
              (pairError && !hasSecret ? pairError : undefined)
            }
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                type="password"
                autoComplete="new-password"
                spellCheck={false}
                placeholder={isEdit ? "Unchanged" : ""}
                value={secretAccessKey}
                onChange={(e) => setSecretAccessKey(e.target.value)}
              />
            )}
          </Field>
        </div>
        <p className="field-hint">
          The keys need permission to write and delete objects under the folder. Test write checks
          that once you have saved.
        </p>
        <fieldset className="choice choice-row">
          <legend className="field-label">Schedule</legend>
          {SCHEDULES.map(([id, label, detail]) => (
            <label key={id} className="choice-option" data-checked={schedule === id}>
              <input
                type="radio"
                name="trace-export-schedule"
                checked={schedule === id}
                onChange={() => setSchedule(id)}
              />
              <span>
                <strong>{label}</strong>
                <span className="muted">{detail}</span>
              </span>
            </label>
          ))}
        </fieldset>
        {isEdit ? null : (
          <p className="field-hint">
            Exports start with the current {schedule === "hourly" ? "hour" : "day"}; traces stored
            before it are not copied.
          </p>
        )}
        <label className="checkbox">
          <input
            type="checkbox"
            checked={isEnabled}
            onChange={(e) => setIsEnabled(e.target.checked)}
          />
          Export to this bucket
        </label>
      </form>
    </Dialog>
  );
}

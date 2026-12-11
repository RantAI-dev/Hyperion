import { useState } from "react";
import { ErrorCallout } from "../../components/Feedback";
import { LoadMore } from "../../components/LoadMore";
import { ago, when } from "../../lib/format";
import { usePaged } from "../../lib/hooks";
import type { PromptLabelEvent } from "../../lib/types";
import { describeMove } from "./labelMoves";

/**
 * The labels a prompt has, each with the version it serves and, on request, every move it made.
 * Rolling back is moving a label to a version it pointed at before, so each earlier version in a
 * label's history offers that move.
 */
export function PromptLabels({
  projectId,
  promptId,
  labels,
  isMoving,
  onMove,
}: {
  projectId: string;
  promptId: string;
  labels: Record<string, number>;
  isMoving: boolean;
  onMove: (label: string, version: number) => void;
}) {
  const [open, setOpen] = useState<string | null>(null);
  const names = Object.keys(labels).sort((a, b) =>
    a === "production" ? -1 : b === "production" ? 1 : a.localeCompare(b),
  );
  if (names.length === 0) {
    return (
      <p className="faint">
        No labels yet. Give a version the <span className="data">production</span> label and your
        app can fetch it by name.
      </p>
    );
  }
  return (
    <ul className="label-list">
      {names.map((name) => (
        <li key={name}>
          <div className="label-line">
            <span className="tag" data-zone={name === "production" ? "ok" : undefined}>
              {name}
            </span>
            <span>serves v{labels[name]}</span>
            <button
              type="button"
              className="btn btn-sm btn-ghost"
              aria-expanded={open === name}
              aria-controls={`label-history-${name}`}
              onClick={() => setOpen(open === name ? null : name)}
            >
              {open === name ? "Hide history" : "History"}
            </button>
          </div>
          {open === name ? (
            <LabelHistory
              id={`label-history-${name}`}
              projectId={projectId}
              promptId={promptId}
              label={name}
              current={labels[name] ?? null}
              isMoving={isMoving}
              onMove={(version) => onMove(name, version)}
            />
          ) : null}
        </li>
      ))}
    </ul>
  );
}

function LabelHistory({
  id,
  projectId,
  promptId,
  label,
  current,
  isMoving,
  onMove,
}: {
  id: string;
  projectId: string;
  promptId: string;
  label: string;
  current: number | null;
  isMoving: boolean;
  onMove: (version: number) => void;
}) {
  const history = usePaged<PromptLabelEvent>(
    ["prompt-label-history", projectId, promptId, label],
    `/v1/projects/${projectId}/prompts/${promptId}/labels/${encodeURIComponent(label)}/history`,
  );
  if (history.isPending) {
    return (
      <p id={id} className="faint" aria-busy="true">
        Loading history…
      </p>
    );
  }
  if (history.isError) {
    return (
      <div id={id}>
        <ErrorCallout error={history.error} retry={() => history.refetch()} />
      </div>
    );
  }
  if (history.rows.length === 0) {
    return (
      <p id={id} className="faint">
        This label was set before Hyperion kept a history of its moves.
      </p>
    );
  }
  // Each version a label served before, once, newest first: the versions it can roll back to.
  const offered = new Set<number>();
  return (
    <div id={id} className="label-history">
      <ol>
        {history.rows.map((event) => {
          const target = event.version;
          const canRollBack = target !== null && target !== current && !offered.has(target);
          if (canRollBack) offered.add(target);
          return (
            <li key={`${event.createdAt}-${event.previousVersion}-${event.version}`}>
              <div className="label-move">
                <span>{describeMove(event)}</span>
                <span className="muted">
                  {event.actor.name}
                  {event.actor.kind === "api_key" ? " (API key)" : ""}
                </span>
                <time className="faint" dateTime={event.createdAt} title={when(event.createdAt)}>
                  {ago(event.createdAt)}
                </time>
              </div>
              {canRollBack ? (
                <button
                  type="button"
                  className="btn btn-sm btn-ghost"
                  disabled={isMoving}
                  onClick={() => onMove(target)}
                >
                  Move {label} back to v{target}
                </button>
              ) : null}
            </li>
          );
        })}
      </ol>
      <LoadMore
        hasNext={history.hasNextPage}
        isLoading={history.isFetchingNextPage}
        onClick={() => history.fetchNextPage()}
      />
    </div>
  );
}

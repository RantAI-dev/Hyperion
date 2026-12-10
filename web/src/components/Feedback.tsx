import { AlertTriangle, CircleAlert } from "lucide-react";
import type { ReactNode } from "react";
import { ApiError } from "../lib/api";

export function Empty({
  title,
  children,
  action,
}: {
  title: string;
  children?: ReactNode;
  action?: ReactNode;
}) {
  return (
    <div className="empty">
      <h3>{title}</h3>
      {children ? <p>{children}</p> : null}
      {action}
    </div>
  );
}

export function ErrorCallout({ error, retry }: { error: unknown; retry?: () => void }) {
  const message =
    error instanceof ApiError
      ? error.message
      : "Something went wrong on our side. Try again in a moment.";
  const requestId = error instanceof ApiError && error.requestId ? error.requestId : null;
  // A form that shows a field inline never reaches here with it; the rest must still be read.
  const details = error instanceof ApiError ? error.fieldErrors.map((e) => e.message) : [];
  return (
    <div className="callout" data-tone="error" role="alert">
      <CircleAlert size={16} />
      <div>
        <p>{message}</p>
        {details.length > 0 ? (
          <ul className="callout-list">
            {details.map((d) => (
              <li key={d}>{d}</li>
            ))}
          </ul>
        ) : null}
        {requestId ? <p className="faint data">Request {requestId}</p> : null}
        {retry ? (
          <button
            type="button"
            className="btn btn-sm"
            style={{ marginTop: "var(--s-2)" }}
            onClick={retry}
          >
            Try again
          </button>
        ) : null}
      </div>
    </div>
  );
}

export function Warning({ children }: { children: ReactNode }) {
  return (
    <div className="callout" data-tone="warn">
      <AlertTriangle size={16} />
      <div>{children}</div>
    </div>
  );
}

const SKELETON_KEYS = Array.from({ length: 24 }, (_, n) => `skeleton-${n}`);

export function SkeletonRows({ rows = 5, height = "1.1rem" }: { rows?: number; height?: string }) {
  return (
    <div
      style={{ display: "grid", gap: "0.75rem", padding: "var(--s-4)" }}
      role="status"
      aria-busy="true"
      aria-label="Loading"
    >
      {SKELETON_KEYS.slice(0, rows).map((key, n) => (
        <div key={key} className="skeleton" style={{ height, width: `${92 - ((n * 13) % 30)}%` }} />
      ))}
    </div>
  );
}

import type { RunStatus } from "../lib/types";

type Tone = "pass" | "fail" | "running" | "idle" | "warn";

/** A state shown as shape and word together, never colour alone. */
export function Mark({ tone, children }: { tone: Tone; children: React.ReactNode }) {
  return (
    <span className="mark" data-tone={tone}>
      {children}
    </span>
  );
}

const RUN_TONE: Record<RunStatus, Tone> = {
  queued: "idle",
  running: "running",
  succeeded: "pass",
  failed: "fail",
  cancelled: "idle",
};

const RUN_LABEL: Record<RunStatus, string> = {
  queued: "Queued",
  running: "Running",
  succeeded: "Finished",
  failed: "Failed",
  cancelled: "Cancelled",
};

export function RunStatusMark({ status }: { status: RunStatus }) {
  return <Mark tone={RUN_TONE[status]}>{RUN_LABEL[status]}</Mark>;
}

export function GateMark({ isPassed }: { isPassed: boolean | null | undefined }) {
  if (isPassed === null || isPassed === undefined) return <Mark tone="idle">No gate</Mark>;
  return isPassed ? <Mark tone="pass">Gate passed</Mark> : <Mark tone="fail">Gate failed</Mark>;
}

export function PassMark({ isPassed }: { isPassed: boolean }) {
  return isPassed ? <Mark tone="pass">Pass</Mark> : <Mark tone="fail">Fail</Mark>;
}

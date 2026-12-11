import { ApiError } from "../../lib/api";

export interface LineError {
  line: number;
  message: string;
}

/** The rows a rejected import names, 1-based as an editor shows them; empty for any other error. */
export function importLineErrors(error: unknown): LineError[] {
  if (!(error instanceof ApiError)) return [];
  const rows = error.details.errors;
  if (!Array.isArray(rows)) return [];
  return rows.flatMap((row) =>
    typeof row === "object" &&
    row !== null &&
    typeof (row as LineError).line === "number" &&
    typeof (row as LineError).message === "string"
      ? [{ line: (row as LineError).line, message: (row as LineError).message }]
      : [],
  );
}

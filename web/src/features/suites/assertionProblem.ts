import type { Assertion } from "../../lib/types";
import { kindOf } from "./assertionKinds";

/**
 * What a person must fix before the server will accept this assertion, or null.
 * Mirrors `validate_kind_shape` in hyperion-core, so the dialog says it before a 422 does.
 */
export function assertionProblem(a: Assertion): string | null {
  const kind = kindOf(a.type);
  if (!kind) return null;
  const blankList = (v: unknown) => !Array.isArray(v) || v.length === 0;
  switch (kind.param) {
    case "values":
      return blankList(a.values) ? `${kind.label}: add at least one value.` : null;
    case "names":
      return blankList(a.names) ? `${kind.label}: add at least one tool name.` : null;
    case "tool":
    case "toolArgs":
      return typeof a.name === "string" && a.name.trim() ? null : `${kind.label}: name the tool.`;
    case "toolPattern":
      return patternProblem(a.pattern, kind.label);
    case "max":
      return typeof a.max === "number" && a.max >= 0 ? null : `${kind.label}: enter a limit.`;
    case "http":
      return httpProblem(a, kind.label);
    case "template":
      return typeof a.template === "string" && a.template
        ? null
        : `${kind.label}: choose which one.`;
    default:
      return null;
  }
}

const TIMEOUT_MS = { min: 1000, max: 30000 };

function httpProblem(a: Assertion, label: string): string | null {
  const url = typeof a.url === "string" ? a.url.trim() : "";
  if (!/^https?:\/\/\S+$/.test(url)) return `${label}: enter an http:// or https:// URL.`;
  const timeout = a.timeoutMs;
  if (
    timeout !== undefined &&
    !(
      typeof timeout === "number" &&
      Number.isInteger(timeout) &&
      timeout >= TIMEOUT_MS.min &&
      timeout <= TIMEOUT_MS.max
    )
  ) {
    return `${label}: use a time limit from ${TIMEOUT_MS.min} to ${TIMEOUT_MS.max} ms.`;
  }
  const headers = (a.headers ?? {}) as Record<string, unknown>;
  if (Object.keys(headers).some((name) => !/^[!#$%&'*+.^_`|~0-9A-Za-z-]+$/.test(name))) {
    return `${label}: a header name has a space or a character headers cannot carry.`;
  }
  return null;
}

/** The server compiles the pattern as a Rust regex; one JavaScript cannot parse is wrong in both. */
function patternProblem(pattern: unknown, label: string): string | null {
  if (typeof pattern !== "string" || !pattern.trim()) return `${label}: enter a pattern.`;
  try {
    new RegExp(pattern);
    return null;
  } catch {
    return `${label}: the pattern does not parse.`;
  }
}

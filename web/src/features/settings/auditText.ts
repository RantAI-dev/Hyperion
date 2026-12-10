import type { AuditEvent } from "../../lib/types";

const RESOURCE: Record<string, string> = {
  annotation_queue: "Review queue",
  api_key: "API key",
  case: "Case",
  dataset: "Dataset",
  embed_key: "Embed key",
  judge: "Judge",
  member: "Member",
  online_evaluator: "Scorer",
  org: "Organisation",
  playground: "Playground",
  project: "Project",
  prompt: "Prompt",
  secret: "Secret",
  slo: "Objective",
  suite: "Suite",
  target: "Agent",
  target_version: "Agent version",
  webhook: "Webhook",
};

const VERB: Record<string, string> = {
  called: "run",
  opted_out: "opted out",
  pushed: "pushed from code",
  replayed: "replayed",
  role_changed: "role changed",
  set: "set",
};

/** "api_key.created" → "API key created". Unknown actions still read, with underscores spaced. */
export function actionText(action: string): string {
  const dot = action.lastIndexOf(".");
  const resource = dot === -1 ? action : action.slice(0, dot);
  const verb = dot === -1 ? "" : action.slice(dot + 1);
  const noun = RESOURCE[resource] ?? capitalise(resource.replaceAll("_", " "));
  const done = VERB[verb] ?? verb.replaceAll("_", " ");
  return done ? `${noun} ${done}` : noun;
}

/**
 * The name a person recognises the changed thing by, from the event's data, if it has one.
 * `isCode` marks identifiers (keys, slugs, emails, versions) that read best in the data face.
 */
export function subjectText(
  event: Pick<AuditEvent, "data">,
): { text: string; isCode: boolean } | null {
  for (const key of ["name", "key", "slug", "email", "url", "version"] as const) {
    const value = event.data[key];
    const isCode = key !== "name";
    if (typeof value === "string" && value.trim()) return { text: value, isCode };
    if (typeof value === "number")
      return { text: key === "version" ? `v${value}` : String(value), isCode };
  }
  return null;
}

/** Who did it: a member's name when the id is a known member, otherwise the kind of caller. */
export function actorText(
  event: Pick<AuditEvent, "actorType" | "actorId">,
  names: ReadonlyMap<string, string>,
): string {
  switch (event.actorType) {
    case "user":
      return (event.actorId && names.get(event.actorId)) ?? "A former member";
    case "api_key":
      return "An API key";
    case "embed":
      return "An embedded view";
    case "system":
      return "Hyperion";
    default:
      return capitalise(String(event.actorType).replaceAll("_", " "));
  }
}

function capitalise(text: string): string {
  return text.charAt(0).toUpperCase() + text.slice(1);
}

import type { AlertChannel, AlertChannelEvent } from "../../lib/types";

/** Every event a webhook or an alert channel can subscribe to, in the order forms list them. */
export const EVENTS: [AlertChannelEvent, string][] = [
  ["run.completed", "A run finished"],
  ["run.regressed", "A run regressed against the previous version"],
  ["slo.breached", "An objective was missed"],
  ["slo.recovered", "An objective recovered"],
  ["redteam.finding_found", "A red-team scan found something"],
  ["feedback.received", "A user gave feedback"],
];

/** A finished run or a piece of feedback is not an incident, so PagerDuty is offered only these. */
const PAGERDUTY_EVENTS: ReadonlySet<AlertChannelEvent> = new Set([
  "slo.breached",
  "slo.recovered",
  "run.regressed",
  "redteam.finding_found",
]);

export type ChannelKind = AlertChannel["kind"];

export function eventsFor(kind: ChannelKind): [AlertChannelEvent, string][] {
  return kind === "pagerduty" ? EVENTS.filter(([id]) => PAGERDUTY_EVENTS.has(id)) : EVENTS;
}

/** What a new channel starts subscribed to: the events that need someone to act. */
export function defaultEvents(kind: ChannelKind): AlertChannelEvent[] {
  return kind === "pagerduty"
    ? ["slo.breached", "slo.recovered"]
    : ["slo.breached", "slo.recovered", "run.regressed"];
}

/** Keeps only the events the kind allows, for when a draft switches between Slack and PagerDuty. */
export function eventsAllowed(kind: ChannelKind, events: AlertChannelEvent[]): AlertChannelEvent[] {
  return kind === "pagerduty" ? events.filter((e) => PAGERDUTY_EVENTS.has(e)) : events;
}

const SHORT: Record<AlertChannelEvent, string> = {
  "run.completed": "finished runs",
  "run.regressed": "regressions",
  "slo.breached": "missed objectives",
  "slo.recovered": "recoveries",
  "redteam.finding_found": "red-team findings",
  "feedback.received": "feedback",
};

/** "Missed objectives, recoveries and regressions": the events in a sentence, in form order. */
export function eventsSentence(events: AlertChannelEvent[]): string {
  const words = EVENTS.filter(([id]) => events.includes(id)).map(([id]) => SHORT[id]);
  if (words.length === 0) return "Nothing";
  const text =
    words.length === 1
      ? (words[0] ?? "")
      : `${words.slice(0, -1).join(", ")} and ${words[words.length - 1]}`;
  return text.charAt(0).toUpperCase() + text.slice(1);
}

export const KIND_LABEL: Record<ChannelKind, string> = { slack: "Slack", pagerduty: "PagerDuty" };

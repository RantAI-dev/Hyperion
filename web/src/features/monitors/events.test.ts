import { describe, expect, test } from "bun:test";
import { defaultEvents, eventsAllowed, eventsFor, eventsSentence } from "./events";

describe("alert channel events", () => {
  test("PagerDuty is offered only incidents", () => {
    const ids = eventsFor("pagerduty").map(([id]) => id);
    expect(ids).toEqual([
      "run.regressed",
      "slo.breached",
      "slo.recovered",
      "redteam.finding_found",
    ]);
    expect(eventsFor("slack")).toHaveLength(6);
  });
  test("switching to PagerDuty drops what it cannot take", () => {
    expect(eventsAllowed("pagerduty", ["feedback.received", "slo.breached"])).toEqual([
      "slo.breached",
    ]);
    expect(eventsAllowed("slack", ["feedback.received"])).toEqual(["feedback.received"]);
  });
  test("defaults fit their kind", () => {
    for (const kind of ["slack", "pagerduty"] as const)
      expect(eventsAllowed(kind, defaultEvents(kind))).toEqual(defaultEvents(kind));
  });
  test("the sentence follows form order", () => {
    expect(eventsSentence(["slo.recovered", "slo.breached"])).toBe(
      "Missed objectives and recoveries",
    );
    expect(eventsSentence(["run.regressed", "slo.breached", "feedback.received"])).toBe(
      "Regressions, missed objectives and feedback",
    );
    expect(eventsSentence(["run.completed"])).toBe("Finished runs");
    expect(eventsSentence([])).toBe("Nothing");
  });
});

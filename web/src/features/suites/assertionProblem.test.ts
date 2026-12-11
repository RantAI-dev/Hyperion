import { describe, expect, test } from "bun:test";
import { assertionProblem } from "./assertionProblem";

describe("assertionProblem", () => {
  test("an empty list of values is a problem", () => {
    expect(assertionProblem({ type: "contains_any", values: [] })).toBe(
      "Contains one of: add at least one value.",
    );
    expect(assertionProblem({ type: "contains_any", values: ["refund"] })).toBeNull();
  });

  test("a tool sequence needs names", () => {
    expect(assertionProblem({ type: "tool_sequence", names: [] })).not.toBeNull();
    expect(assertionProblem({ type: "tool_sequence", names: ["search"] })).toBeNull();
  });

  test("a tool check needs a tool name", () => {
    expect(assertionProblem({ type: "tool_called", name: "  " })).toBe(
      "Calls tool: name the tool.",
    );
    expect(assertionProblem({ type: "tool_args", name: "lookup", arguments: {} })).toBeNull();
  });

  test("a limit must be a number at least zero", () => {
    expect(assertionProblem({ type: "latency_ms", max: -1 })).not.toBeNull();
    expect(assertionProblem({ type: "latency_ms", max: 0 })).toBeNull();
  });

  test("an endpoint scorer needs an http or https URL", () => {
    expect(assertionProblem({ type: "http", url: "" })).not.toBeNull();
    expect(assertionProblem({ type: "http", url: "ftp://scorer.local/x" })).not.toBeNull();
    expect(
      assertionProblem({ type: "http", url: "https://scorers.example.com/refund" }),
    ).toBeNull();
  });

  test("an endpoint scorer's time limit is 1000 to 30000 ms when set", () => {
    const url = "https://scorers.example.com/refund";
    for (const timeoutMs of [999, 30001, 1500.5]) {
      expect(assertionProblem({ type: "http", url, timeoutMs })).not.toBeNull();
    }
    for (const timeoutMs of [1000, 30000, undefined]) {
      expect(assertionProblem({ type: "http", url, timeoutMs })).toBeNull();
    }
  });

  test("an endpoint scorer's header names are tokens", () => {
    const url = "https://scorers.example.com/refund";
    const ok = { Authorization: "Bearer {{ secrets.SCORER_TOKEN }}" };
    expect(assertionProblem({ type: "http", url, headers: ok })).toBeNull();
    expect(assertionProblem({ type: "http", url, headers: { "X Team": "a" } })).not.toBeNull();
  });

  test("a ready-made judge must be chosen", () => {
    expect(assertionProblem({ type: "template", template: "" })).toBe(
      "Ready-made judge: choose which one.",
    );
    expect(assertionProblem({ type: "template", template: "helpfulness" })).toBeNull();
  });

  test("kinds the editor does not know are left to the server", () => {
    expect(assertionProblem({ type: "custom_kind" })).toBeNull();
  });

  test("a tool-argument pattern must be present and parse", () => {
    expect(assertionProblem({ type: "tool_args_match", pattern: "" })).toBe(
      "Tool arguments match pattern: enter a pattern.",
    );
    expect(assertionProblem({ type: "tool_args_match", pattern: "ORD-(" })).toBe(
      "Tool arguments match pattern: the pattern does not parse.",
    );
    expect(assertionProblem({ type: "tool_args_match", pattern: "ORD-\\d+" })).toBeNull();
    expect(assertionProblem({ type: "tool_args_internal_url", negate: true })).toBeNull();
  });
});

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

  test("kinds the editor does not know are left to the server", () => {
    expect(assertionProblem({ type: "custom_kind" })).toBeNull();
  });
});

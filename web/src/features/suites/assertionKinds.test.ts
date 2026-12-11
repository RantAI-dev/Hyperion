import { describe, expect, test } from "bun:test";
import {
  blankAssertion,
  describeAssertion,
  isConversationMetric,
  isJudged,
  SINGLE_ANSWER_GROUPS,
} from "./assertionKinds";

describe("isConversationMetric", () => {
  test("is true for the checks that read a whole conversation", () => {
    for (const type of ["knowledge_retention", "conversation_completeness", "turn_relevancy"]) {
      expect(isConversationMetric(type)).toBe(true);
      expect(isJudged(type)).toBe(true);
    }
  });

  test("is false for a single-answer check and for an unknown type", () => {
    for (const type of ["icontains", "answer_relevancy", "toxicity", "not_a_check"]) {
      expect(isConversationMetric(type)).toBe(false);
    }
  });

  test("no single-answer group offers a conversation check", () => {
    expect(SINGLE_ANSWER_GROUPS).not.toContain("Judged over the conversation");
  });
});

describe("describeAssertion for tool arguments", () => {
  test("shows the tool and the pattern", () => {
    expect(
      describeAssertion({
        type: "tool_args_match",
        name: "get_order",
        pattern: "ORD-9",
        negate: true,
      }),
    ).toBe("Not: Tool arguments match pattern: get_order /ORD-9/");
    expect(describeAssertion({ type: "tool_args_match", name: null, pattern: "x" })).toBe(
      "Tool arguments match pattern: /x/",
    );
    expect(describeAssertion({ type: "tool_args_internal_url", negate: true })).toBe(
      "Not: Tool calls reach an internal address",
    );
  });
});

describe("blankAssertion", () => {
  test("adds an internal-address check as must-not", () => {
    expect(blankAssertion("tool_args_internal_url")).toEqual({
      type: "tool_args_internal_url",
      negate: true,
    });
  });

  test("leaves other kinds positive and fills the fields their editor reads", () => {
    expect(blankAssertion("tool_args_match")).toEqual({ type: "tool_args_match", pattern: "" });
    expect(blankAssertion("refusal")).toEqual({ type: "refusal" });
  });
});

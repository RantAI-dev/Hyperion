import { describe, expect, test } from "bun:test";
import { isConversationMetric, isJudged, SINGLE_ANSWER_GROUPS } from "./assertionKinds";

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

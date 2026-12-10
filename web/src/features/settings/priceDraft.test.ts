import { describe, expect, test } from "bun:test";
import { dollars, draftProblem, fromDraft, toDraft } from "./priceDraft";

const stored = {
  provider: "openai",
  modelPrefix: "gpt-4o-mini",
  inputMicroUsdPerMtok: 150_000,
  outputMicroUsdPerMtok: 600_000,
};

describe("price drafts", () => {
  test("a stored price round-trips through the dollars a person types", () => {
    const draft = toDraft(stored);
    expect(draft.input).toBe("0.15");
    expect(draft.output).toBe("0.60");
    expect(dollars(4_000_000)).toBe("4.00");
    expect(fromDraft(draft)).toEqual(stored);
    expect(dollars(1)).toBe("0.000001");
  });

  test("a new row starts empty and cannot be saved", () => {
    const draft = toDraft(stored, true);
    expect(draft.input).toBe("");
    expect(draftProblem({ ...draft, modelPrefix: "" }, [])).toBe(
      "A row needs the start of a model name.",
    );
    expect(draftProblem(draft, [])).toContain("needs input and output prices");
  });

  test("a negative or worded price and a repeated prefix are refused", () => {
    const row = toDraft(stored);
    expect(draftProblem({ ...row, input: "-1" }, [])).not.toBeNull();
    expect(draftProblem({ ...row, input: "free" }, [])).not.toBeNull();
    expect(draftProblem(row, [toDraft(stored)])).toBe("openai lists gpt-4o-mini twice.");
    expect(draftProblem(row, [])).toBeNull();
  });
});

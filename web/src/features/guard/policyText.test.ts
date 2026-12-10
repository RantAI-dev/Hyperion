import { describe, expect, test } from "bun:test";
import { latency, redactPhrase, textVariable } from "./policyText";

describe("guard policy text", () => {
  test("redaction reads as short kind names", () => {
    expect(redactPhrase([])).toBe("Nothing");
    expect(redactPhrase(["email", "nik"])).toBe("Email, NIK");
    expect(redactPhrase(["credit_card", "phone", "iban"])).toBe("Card, Phone, IBAN");
    expect(redactPhrase(["passport"])).toBe("passport");
  });

  test("latency keeps sub-millisecond precision", () => {
    expect(latency(0.042)).toBe("0.04 ms");
    expect(latency(3.26)).toBe("3.3 ms");
    expect(latency(41.6)).toBe("42 ms");
  });

  test("the snippet names the text by stage", () => {
    expect(textVariable({ stage: "input" })).toBe("message");
    expect(textVariable({ stage: "output" })).toBe("answer");
  });
});

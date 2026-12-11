import { describe, expect, test } from "bun:test";
import { ROLE_CHOICES, roleChoiceOf, roleSavedText } from "./scimRoles";

describe("scim roles", () => {
  test("no role maps to the empty select value", () => {
    expect(roleChoiceOf(null).value).toBe("");
    expect(ROLE_CHOICES[0]?.value).toBe("");
  });
  test("each role has a choice", () => {
    expect(roleChoiceOf("admin").short).toBe("Admin");
    expect(roleChoiceOf("viewer").short).toBe("Viewer");
  });
  test("the toast names the group and the role", () => {
    expect(roleSavedText("Engineering", "member")).toBe("Engineering now grants Member");
    expect(roleSavedText("Contractors", null)).toBe("Contractors no longer grants a role");
  });
});

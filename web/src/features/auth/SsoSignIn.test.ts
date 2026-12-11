import { describe, expect, test } from "bun:test";
import { ssoErrorText, ssoStartUrl } from "./SsoSignIn";

describe("ssoStartUrl", () => {
  test("a slug cannot change the path it starts", () => {
    expect(ssoStartUrl("acme")).toBe("/v1/auth/sso/acme/start");
    expect(ssoStartUrl("../admin")).toBe("/v1/auth/sso/..%2Fadmin/start");
  });
});

describe("ssoErrorText", () => {
  test("an account conflict tells the person who can fix it", () => {
    expect(ssoErrorText("sso_account_conflict")).toContain("Ask an owner");
  });

  test("an unknown code still says sign-in did not finish", () => {
    expect(ssoErrorText("something_new")).toContain("didn't finish");
  });
});

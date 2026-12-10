import { describe, expect, test } from "bun:test";
import { expiresSoon, readClaims } from "./claims";

const encode = (value: unknown) =>
  btoa(String.fromCharCode(...new TextEncoder().encode(JSON.stringify(value))))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
const jwt = (payload: unknown) => `${encode({ alg: "HS256" })}.${encode(payload)}.sig`;

describe("readClaims", () => {
  test("reads project, target, views, permissions and expiry", () => {
    const claims = readClaims(
      jwt({
        project: "p1",
        target: "t1",
        views: ["agent_quality"],
        permissions: ["read"],
        exp: 10,
      }),
    );
    expect(claims).toEqual({
      project: "p1",
      target: "t1",
      views: ["agent_quality"],
      permissions: ["read"],
      exp: 10,
    });
  });

  test("handles base64url padding and non-ASCII text", () => {
    const claims = readClaims(jwt({ project: "proyek-ü", sub: "pengguna ñ" }));
    expect(claims?.project).toBe("proyek-ü");
    expect(claims?.target).toBeNull();
    expect(claims?.views).toEqual([]);
  });

  test("rejects tokens without a project or with an unreadable payload", () => {
    expect(readClaims("")).toBeNull();
    expect(readClaims("abc")).toBeNull();
    expect(readClaims("a.%%%.c")).toBeNull();
    expect(readClaims(jwt({ target: "t1" }))).toBeNull();
    expect(readClaims(jwt(["project"]))).toBeNull();
  });

  test("drops non-string entries in lists", () => {
    expect(readClaims(jwt({ project: "p", permissions: ["read", 3, null] }))?.permissions).toEqual([
      "read",
    ]);
  });
});

describe("expiresSoon", () => {
  const base = { project: "p", target: null, views: [], permissions: [] };
  test("is true inside the margin and after expiry", () => {
    expect(expiresSoon({ ...base, exp: 100 }, 80_000)).toBe(true);
    expect(expiresSoon({ ...base, exp: 100 }, 200_000)).toBe(true);
  });
  test("is false well before expiry and without an exp claim", () => {
    expect(expiresSoon({ ...base, exp: 100 }, 10_000)).toBe(false);
    expect(expiresSoon({ ...base, exp: null }, 10_000)).toBe(false);
  });
});

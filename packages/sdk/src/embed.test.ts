import { describe, expect, test } from "bun:test";
import { signEmbedToken } from "./embed";

const decode = (part: string) =>
  JSON.parse(
    atob(
      part
        .replace(/-/g, "+")
        .replace(/_/g, "/")
        .padEnd(Math.ceil(part.length / 4) * 4, "="),
    ),
  );

const base = {
  secret: "s3cret-value",
  keyId: "ek_1",
  org: "o1",
  project: "p1",
  views: ["agent_quality" as const],
  subject: "user-42",
  now: new Date("2026-12-10T08:00:00Z"),
};

describe("signEmbedToken", () => {
  test("writes the claims the server expects", async () => {
    const [header, payload] = (
      await signEmbedToken({ ...base, target: "t1", ttlSeconds: 600 })
    ).split(".");
    expect(decode(header ?? "")).toEqual({ alg: "HS256", typ: "JWT", kid: "ek_1" });
    expect(decode(payload ?? "")).toEqual({
      iss: "ek_1",
      sub: "user-42",
      org: "o1",
      project: "p1",
      target: "t1",
      views: ["agent_quality"],
      permissions: ["read"],
      iat: 1_796_889_600,
      exp: 1_796_890_200,
    });
  });

  test("the signature verifies with the secret and not with another", async () => {
    const token = await signEmbedToken(base);
    const [h, p, s] = token.split(".");
    const sig = Uint8Array.from(
      atob((s ?? "").replace(/-/g, "+").replace(/_/g, "/").padEnd(44, "=")),
      (c) => c.charCodeAt(0),
    );
    const verify = async (secret: string) => {
      const key = await crypto.subtle.importKey(
        "raw",
        new TextEncoder().encode(secret),
        { name: "HMAC", hash: "SHA-256" },
        false,
        ["verify"],
      );
      return crypto.subtle.verify("HMAC", key, sig, new TextEncoder().encode(`${h}.${p}`));
    };
    expect(await verify("s3cret-value")).toBe(true);
    expect(await verify("other")).toBe(false);
  });

  test("rejects lifetimes the server would refuse and empty input", async () => {
    await expect(signEmbedToken({ ...base, ttlSeconds: 3601 })).rejects.toThrow(RangeError);
    await expect(signEmbedToken({ ...base, ttlSeconds: 30 })).rejects.toThrow(RangeError);
    await expect(signEmbedToken({ ...base, ttlSeconds: 90.5 })).rejects.toThrow(RangeError);
    await expect(signEmbedToken({ ...base, secret: "" })).rejects.toThrow(TypeError);
    await expect(signEmbedToken({ ...base, views: [] })).rejects.toThrow(TypeError);
  });
});

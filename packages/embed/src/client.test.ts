import { describe, expect, test } from "bun:test";
import { EmbedApiError, HyperionClient } from "./client";

const encode = (value: unknown) => btoa(JSON.stringify(value)).replace(/=+$/, "");
const token = (project: string, exp = 4_000_000_000, permissions = ["read"]) =>
  `h.${encode({ project, exp, permissions })}.s`;

function recorder(responses: Response[]) {
  const calls: { url: string; init: RequestInit }[] = [];
  const fetcher = (async (url: string, init: RequestInit) => {
    calls.push({ url, init });
    const next = responses.shift();
    if (!next) throw new Error("unexpected request");
    return next;
  }) as unknown as typeof fetch;
  return { calls, fetcher };
}

function headers(calls: { init: RequestInit }[], index: number): Headers {
  const call = calls[index];
  if (!call) throw new Error(`request ${index} was not sent`);
  return call.init.headers as Headers;
}

describe("HyperionClient", () => {
  test("scopes requests to the token's project and sends the bearer token", async () => {
    const { calls, fetcher } = recorder([Response.json({ ok: 1 })]);
    const client = new HyperionClient({
      baseUrl: "https://h.example/",
      token: token("p1"),
      fetch: fetcher,
    });
    expect(await client.get("/targets/t1")).toEqual({ ok: 1 });
    expect(calls[0]?.url).toBe("https://h.example/v1/projects/p1/targets/t1");
    expect(headers(calls, 0).get("Authorization")).toBe(`Bearer ${token("p1")}`);
    expect(calls[0]?.init.credentials).toBe("omit");
  });

  test("turns an error body into an EmbedApiError with its code", async () => {
    const { fetcher } = recorder([
      Response.json(
        { error: { code: "not_found", message: "No.", requestId: "r1" } },
        { status: 404 },
      ),
    ]);
    const client = new HyperionClient({ baseUrl: "", token: token("p1"), fetch: fetcher });
    const error = await client.get("/runs/x").catch((e: unknown) => e);
    expect(error).toBeInstanceOf(EmbedApiError);
    expect((error as EmbedApiError).status).toBe(404);
    expect((error as EmbedApiError).code).toBe("not_found");
  });

  test("a non-JSON failure still reports its status", async () => {
    const { fetcher } = recorder([new Response("<html>bad gateway</html>", { status: 502 })]);
    const client = new HyperionClient({ baseUrl: "", token: token("p1"), fetch: fetcher });
    const error = (await client.get("/x").catch((e: unknown) => e)) as EmbedApiError;
    expect(error.status).toBe(502);
    expect(error.code).toBe("unavailable");
  });

  test("on 401 asks the provider once for a new token and retries", async () => {
    const { calls, fetcher } = recorder([
      new Response(null, { status: 401 }),
      Response.json({ ok: 2 }),
    ]);
    const seen: string[] = [];
    const client = new HyperionClient({
      baseUrl: "",
      token: token("p1"),
      tokenProvider: async () => token("p1", 4_000_000_001),
      onToken: (t) => seen.push(t),
      fetch: fetcher,
    });
    expect(await client.get("/x")).toEqual({ ok: 2 });
    expect(calls).toHaveLength(2);
    expect(headers(calls, 1).get("Authorization")).toBe(`Bearer ${token("p1", 4_000_000_001)}`);
    expect(seen).toEqual([token("p1", 4_000_000_001)]);
  });

  test("refreshes before sending when the token is about to expire", async () => {
    const { calls, fetcher } = recorder([Response.json({})]);
    const client = new HyperionClient({
      baseUrl: "",
      token: token("p1", 1),
      tokenProvider: async () => token("p1"),
      fetch: fetcher,
    });
    await client.get("/x");
    expect(headers(calls, 0).get("Authorization")).toBe(`Bearer ${token("p1")}`);
  });

  test("without a provider a 401 is returned as is", async () => {
    const { calls, fetcher } = recorder([new Response(null, { status: 401 })]);
    const client = new HyperionClient({ baseUrl: "", token: token("p1"), fetch: fetcher });
    const error = (await client.get("/x").catch((e: unknown) => e)) as EmbedApiError;
    expect(error.status).toBe(401);
    expect(calls).toHaveLength(1);
  });

  test("an unreadable token never sends a request", async () => {
    const { calls, fetcher } = recorder([]);
    const client = new HyperionClient({ baseUrl: "", token: "garbage", fetch: fetcher });
    const error = (await client.get("/x").catch((e: unknown) => e)) as EmbedApiError;
    expect(error.code).toBe("unauthenticated");
    expect(calls).toHaveLength(0);
  });

  test("posts JSON and reads permissions from the token", async () => {
    const { calls, fetcher } = recorder([new Response(null, { status: 204 })]);
    const client = new HyperionClient({
      baseUrl: "",
      token: token("p1", 4_000_000_000, ["read", "feedback"]),
      fetch: fetcher,
    });
    expect(client.can("feedback")).toBe(true);
    expect(client.can("write_cases")).toBe(false);
    await client.post("/feedback", { traceId: "t", value: 1 });
    expect(calls[0]?.init.method).toBe("POST");
    expect(calls[0]?.init.body).toBe('{"traceId":"t","value":1}');
    expect(headers(calls, 0).get("Content-Type")).toBe("application/json");
  });
});

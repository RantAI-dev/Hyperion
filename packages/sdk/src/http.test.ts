import { describe, expect, test } from "bun:test";
import { Http, HyperionError, retryDelay } from "./http";
import { fakeFetch } from "./testing";

const http = (fetcher: typeof fetch) =>
  new Http({ baseUrl: "https://h.example/", apiKey: "hyp_sk_x", fetch: fetcher, maxRetries: 2 });

describe("retryDelay", () => {
  test("honours Retry-After seconds and dates, capped at 20 s", () => {
    expect(retryDelay(0, "3")).toBe(3000);
    expect(retryDelay(0, "999")).toBe(20_000);
    expect(retryDelay(0, new Date(Date.now() + 5_000).toUTCString())).toBeGreaterThan(3_000);
    expect(retryDelay(0, "Wed, 21 Oct 2015 07:28:00 GMT")).toBe(0);
  });
  test("falls back to jittered exponential backoff", () => {
    expect(retryDelay(0, null, () => 0)).toBe(125);
    expect(retryDelay(2, null, () => 1)).toBe(1000);
    expect(retryDelay(30, "nonsense", () => 1)).toBe(20_000);
  });
});

describe("Http", () => {
  test("sends the key, JSON body and query, and parses JSON", async () => {
    const { calls, fetcher } = fakeFetch([Response.json({ ok: true })]);
    const result = await http(fetcher).request("POST", "/v1/x", {
      body: { a: 1 },
      query: { limit: 5, skip: undefined },
    });
    expect(result).toEqual({ ok: true });
    expect(calls[0]?.url).toBe("https://h.example/v1/x?limit=5");
    expect(calls[0]?.headers.get("Authorization")).toBe("Bearer hyp_sk_x");
    expect(calls[0]?.headers.get("Content-Type")).toBe("application/json");
    expect(calls[0]?.body).toBe('{"a":1}');
  });

  test("retries GET on 503 and returns the later success", async () => {
    const { calls, fetcher } = fakeFetch([
      new Response(null, { status: 503, headers: { "Retry-After": "0" } }),
      Response.json({ ok: 2 }),
    ]);
    expect(await http(fetcher).request("GET", "/v1/x")).toEqual({ ok: 2 });
    expect(calls).toHaveLength(2);
  });

  test("never repeats a write without an idempotency key", async () => {
    const { calls, fetcher } = fakeFetch([new Response(null, { status: 503 })]);
    const error = (await http(fetcher)
      .request("POST", "/v1/x", { body: {} })
      .catch((e: unknown) => e)) as HyperionError;
    expect(error.status).toBe(503);
    expect(calls).toHaveLength(1);
  });

  test("repeats a write that carries an idempotency key, with the same key", async () => {
    const { calls, fetcher } = fakeFetch([
      new Response(null, { status: 429, headers: { "Retry-After": "0" } }),
      Response.json({}, { status: 201 }),
    ]);
    await http(fetcher).request("POST", "/v1/x", { body: {}, idempotencyKey: "k1" });
    expect(calls.map((c) => c.headers.get("Idempotency-Key"))).toEqual(["k1", "k1"]);
  });

  test("turns the API error body into HyperionError with code and details", async () => {
    const { fetcher } = fakeFetch([
      Response.json(
        {
          error: {
            code: "budget_exceeded",
            message: "Over.",
            requestId: "r1",
            details: { estimatedCostMicroUsd: 5 },
          },
        },
        { status: 409 },
      ),
    ]);
    const error = (await http(fetcher)
      .request("POST", "/v1/runs", { body: {} })
      .catch((e: unknown) => e)) as HyperionError;
    expect(error).toBeInstanceOf(HyperionError);
    expect(error.code).toBe("budget_exceeded");
    expect(error.requestId).toBe("r1");
    expect(error.details).toEqual({ estimatedCostMicroUsd: 5 });
  });

  test("a network failure after the last retry is unavailable", async () => {
    const { calls, fetcher } = fakeFetch([
      new TypeError("refused"),
      new TypeError("refused"),
      new TypeError("refused"),
    ]);
    const error = (await http(fetcher)
      .request("GET", "/v1/x")
      .catch((e: unknown) => e)) as HyperionError;
    expect(error.code).toBe("unavailable");
    expect(calls).toHaveLength(3);
  });

  test("text responses and 204 are returned as text and undefined", async () => {
    const { fetcher } = fakeFetch([
      new Response("key: x\n", { headers: { "Content-Type": "text/yaml" } }),
      new Response(null, { status: 204 }),
    ]);
    const client = http(fetcher);
    expect(await client.request<string>("GET", "/v1/source")).toBe("key: x\n");
    expect(await client.request("DELETE", "/v1/x")).toBeUndefined();
  });

  test("requires an API key", () => {
    expect(() => new Http({ baseUrl: "https://h.example", apiKey: "" })).toThrow(TypeError);
  });
});

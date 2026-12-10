import { afterEach, describe, expect, test } from "bun:test";
import { ApiError, api } from "./api";

const realFetch = globalThis.fetch;
let seen: { url: string; init: RequestInit } | null = null;

function respond(status: number, body: unknown, headers: Record<string, string> = {}) {
  globalThis.fetch = (async (url: string, init: RequestInit) => {
    seen = { url, init };
    const text = typeof body === "string" ? body : JSON.stringify(body);
    return new Response(status === 204 ? null : text, {
      status,
      headers: { "content-type": "application/json", ...headers },
    });
  }) as typeof fetch;
}

afterEach(() => {
  globalThis.fetch = realFetch;
  seen = null;
});

describe("api", () => {
  test("a caller's Content-Type replaces the default instead of joining it", async () => {
    respond(200, { imported: 2 });
    await api.post("/v1/x/import", "a,b\n1,2", { headers: { "Content-Type": "text/csv" } });
    const headers = new Headers(seen?.init.headers);
    expect(headers.get("content-type")).toBe("text/csv");
    expect(headers.get("x-requested-with")).toBe("hyperion");
  });

  test("GET sends no CSRF header and encodes the query", async () => {
    respond(200, { data: [], nextCursor: null });
    await api.get("/v1/runs", { status: "running", cursor: undefined, limit: 50 });
    expect(seen?.url).toBe("/v1/runs?status=running&limit=50");
    expect(new Headers(seen?.init.headers).get("x-requested-with")).toBeNull();
  });

  test("an error body becomes an ApiError with its code and field errors", async () => {
    respond(400, {
      error: {
        code: "invalid_request",
        message: "Check the fields.",
        requestId: "req_1",
        errors: [{ field: "/name", code: "required", message: "Name is required." }],
      },
    });
    const error = await api.post("/v1/x", {}).catch((e: unknown) => e);
    expect(error).toBeInstanceOf(ApiError);
    const e = error as ApiError;
    expect(e.status).toBe(400);
    expect(e.is("invalid_request")).toBe(true);
    expect(e.fieldError("name")).toBe("Name is required.");
  });

  test("a non-JSON failure maps to the registry code for its status", async () => {
    respond(404, "<html>missing</html>", { "content-type": "text/html", "x-request-id": "req_2" });
    const e = (await api.get("/v1/x").catch((x: unknown) => x)) as ApiError;
    expect(e.code).toBe("not_found");
    expect(e.requestId).toBe("req_2");
  });

  test("204 resolves to undefined", async () => {
    respond(204, "");
    expect(await api.del("/v1/x/1")).toBeUndefined();
  });
});

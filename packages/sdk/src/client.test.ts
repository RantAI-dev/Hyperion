import { describe, expect, test } from "bun:test";
import { Hyperion } from "./client";
import { otlpExporterConfig } from "./otel";
import { fakeFetch } from "./testing";

const client = (fetcher: typeof fetch, project: string | null = "p1") =>
  new Hyperion({
    baseUrl: "https://h.example",
    apiKey: "hyp_sk_x",
    fetch: fetcher,
    ...(project ? { project } : {}),
  });

const run = (status: string) => ({ id: "r1", status });

describe("Hyperion", () => {
  test("publishVersion posts to the agent by key with an idempotency key", async () => {
    const { calls, fetcher } = fakeFetch([
      Response.json({ version: { version: 3 }, runs: [] }, { status: 201 }),
    ]);
    const result = await client(fetcher).targets.publishVersion("support bot", {
      label: "kb 2026-12",
    });
    expect(result.version.version).toBe(3);
    expect(calls[0]?.method).toBe("POST");
    expect(calls[0]?.url).toBe("https://h.example/v1/projects/p1/targets/support%20bot/versions");
    expect(calls[0]?.headers.get("Idempotency-Key")).toMatch(/^[0-9a-f-]{36}$/);
  });

  test("project routes need a project", () => {
    const { fetcher } = fakeFetch([]);
    expect(() => client(fetcher, null).targets.get("x")).toThrow(TypeError);
  });

  test("scores.create posts the batch and returns the stored scores", async () => {
    const { calls, fetcher } = fakeFetch([
      Response.json(
        {
          data: [{ id: "s1", metric: "spawn_answer", value: 0.8, isPassed: true, source: "code" }],
          nextCursor: null,
        },
        { status: 201 },
      ),
    ]);
    const scores = await client(fetcher).scores.create([
      { traceId: "t1", metric: "spawn_answer", value: 0.8, reason: "ok" },
    ]);
    expect(scores[0]?.metric).toBe("spawn_answer");
    expect(scores[0]?.source).toBe("code");
    expect(calls[0]?.method).toBe("POST");
    expect(calls[0]?.url).toBe("https://h.example/v1/projects/p1/scores");
    expect(calls[0]?.headers.get("Idempotency-Key")).toMatch(/^[0-9a-f-]{36}$/);
    const body = JSON.parse(calls[0]?.body ?? "{}");
    expect(body.scores[0].traceId).toBe("t1");
  });

  test("paginate follows nextCursor until it is null", async () => {
    const { calls, fetcher } = fakeFetch([
      Response.json({ data: [{ id: "a" }], nextCursor: "c1" }),
      Response.json({ data: [{ id: "b" }], nextCursor: null }),
    ]);
    const ids: string[] = [];
    for await (const t of client(fetcher).targets.list()) ids.push(t.id);
    expect(ids).toEqual(["a", "b"]);
    expect(calls[1]?.url).toContain("cursor=c1");
  });

  test("users.list pages a filtered sort and users.get encodes the id", async () => {
    const { calls, fetcher } = fakeFetch([
      Response.json({ data: [{ externalUserId: "user-a" }], nextCursor: "c1" }),
      Response.json({ data: [{ externalUserId: "user-b" }], nextCursor: null }),
      Response.json({
        externalUserId: "user-a",
        recentSessions: [],
      }),
    ]);
    const ids: string[] = [];
    for await (const user of client(fetcher).users.list({
      sort: "negative_feedback",
      q: "user-a",
      limit: 1,
      from: "2026-01-01T00:00:00.000Z",
    })) {
      ids.push(user.externalUserId);
    }
    expect(ids).toEqual(["user-a", "user-b"]);
    expect(calls[0]?.url).toContain("/v1/projects/p1/users?");
    expect(calls[0]?.url).toContain("sort=negative_feedback");
    expect(calls[0]?.url).toContain("q=user-a");
    expect(calls[0]?.url).toContain("limit=1");
    expect(calls[1]?.url).toContain("cursor=c1");

    const detail = await client(fetcher).users.get("a b/c");
    expect(detail.externalUserId).toBe("user-a");
    expect(calls[2]?.url).toBe("https://h.example/v1/projects/p1/users/a%20b%2Fc");
  });

  test("runs.wait polls until the run is no longer queued or running", async () => {
    const { calls, fetcher } = fakeFetch([
      Response.json(run("queued")),
      Response.json(run("running")),
      Response.json(run("succeeded")),
    ]);
    const done = await client(fetcher).runs.wait("r1", { intervalMs: 1 });
    expect(done.status).toBe("succeeded");
    expect(calls).toHaveLength(3);
  });

  test("runs.wait gives up with run_not_finished", async () => {
    const { fetcher } = fakeFetch([Response.json(run("running"))]);
    const error = await client(fetcher)
      .runs.wait("r1", { timeoutMs: 0, intervalMs: 5 })
      .catch((e: unknown) => e);
    expect((error as { code: string }).code).toBe("run_not_finished");
  });

  test("gate and runs.start carry waitSeconds and the trigger", async () => {
    const { calls, fetcher } = fakeFetch([
      Response.json({ isPassed: true, reasons: [] }),
      Response.json(run("queued"), { status: 202 }),
    ]);
    await client(fetcher).gate({ runId: "r1", waitSeconds: 25 });
    await client(fetcher).runs.start({ suiteId: "s1", targetId: "t1", trigger: "ci" });
    expect(JSON.parse(calls[0]?.body ?? "{}")).toEqual({ runId: "r1", waitSeconds: 25 });
    expect(JSON.parse(calls[1]?.body ?? "{}").trigger).toBe("ci");
  });

  test("pushSource sends YAML to the suite's key", async () => {
    const { calls, fetcher } = fakeFetch([Response.json({ suite: {}, isChanged: true })]);
    await client(fetcher).suites.pushSource("support-bot", "key: support-bot\n", {
      targetKey: "support-bot",
    });
    expect(calls[0]?.method).toBe("PUT");
    expect(calls[0]?.url).toBe(
      "https://h.example/v1/projects/p1/suites/by-key/support-bot/source?targetKey=support-bot",
    );
    expect(calls[0]?.headers.get("Content-Type")).toBe("application/yaml");
    expect(calls[0]?.body).toBe("key: support-bot\n");
  });

  test("provisioning is not project-scoped", async () => {
    const { calls, fetcher } = fakeFetch([Response.json({ id: "o" })]);
    await client(fetcher, null).provisioning.upsertOrg("tenant-7", { name: "Tenant 7" });
    expect(calls[0]?.url).toBe("https://h.example/v1/provisioning/orgs/tenant-7");
  });

  test("guard posts the text to the policy key and returns the typed decision", async () => {
    const { calls, fetcher } = fakeFetch([
      Response.json({
        decision: "block",
        text: "mail [REDACTED:email]",
        violations: [
          { metric: "prompt_injection", reason: "Text shows a prompt injection attempt." },
        ],
        latencyMs: 3,
      }),
    ]);
    const decision = await client(fetcher).guard("support input", "mail ada@example.com", {
      traceId: "t1",
    });
    expect(decision.decision).toBe("block");
    expect(decision.violations[0]?.metric).toBe("prompt_injection");
    expect(calls[0]?.method).toBe("POST");
    expect(calls[0]?.url).toBe("https://h.example/v1/projects/p1/guard/support%20input");
    expect(JSON.parse(calls[0]?.body ?? "")).toEqual({
      text: "mail ada@example.com",
      traceId: "t1",
    });
  });

  test("guard omits traceId when the caller gives none", async () => {
    const { calls, fetcher } = fakeFetch([
      Response.json({ decision: "allow", text: "hi", violations: [], latencyMs: 1 }),
    ]);
    await client(fetcher).guard("support-input", "hi");
    expect(JSON.parse(calls[0]?.body ?? "")).toEqual({ text: "hi" });
  });

  test("otlpExporterConfig points at the OTLP route with the key", () => {
    expect(otlpExporterConfig({ baseUrl: "https://h.example/", apiKey: "hyp_sk_i" })).toEqual({
      url: "https://h.example/otlp/v1/traces",
      headers: { Authorization: "Bearer hyp_sk_i" },
    });
  });
});

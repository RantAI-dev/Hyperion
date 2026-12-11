import { describe, expect, test } from "bun:test";
import { Hyperion } from "./client";
import { HyperionAttributes } from "./otel";
import { PromptRenderError } from "./prompts";
import { fakeFetch } from "./testing";

let clock = 0;
const now = () => clock;
const client = (fetcher: typeof fetch) =>
  new Hyperion({
    baseUrl: "https://h.example",
    apiKey: "hyp_sk_x",
    project: "p1",
    fetch: fetcher,
    now,
  });

const version = (number: number, template: unknown = `Hello {{ name }}, v${number}`) => ({
  id: `pv${number}`,
  version: number,
  template,
  variables: ["name"],
  model: "gpt-4o-mini",
  params: { temperature: 0.2 },
  note: "",
  createdAt: "2026-12-11T00:00:00.000Z",
});

const promptReply = (number: number, etag: string, template?: unknown) =>
  Response.json(
    {
      id: "pr1",
      key: "reply",
      name: "Reply",
      description: "",
      latestVersion: number,
      labels: { production: number },
      createdAt: "2026-12-11T00:00:00.000Z",
      updatedAt: "2026-12-11T00:00:00.000Z",
      versions: [version(number, template)],
    },
    { headers: { ETag: etag } },
  );

describe("prompts", () => {
  test("fetches the production label by default and renders its variables", async () => {
    clock = 0;
    const { calls, fetcher } = fakeFetch([promptReply(1, '"v1"')]);
    const prompt = await client(fetcher).prompts.get("reply");
    expect(prompt.version).toBe(1);
    expect(prompt.isFallback).toBe(false);
    expect(prompt.variables).toEqual(["name"]);
    expect(prompt.config).toEqual({ temperature: 0.2, model: "gpt-4o-mini" });
    expect(prompt.render({ name: "Ada" })).toBe("Hello Ada, v1");
    expect(calls[0]?.url).toBe("https://h.example/v1/projects/p1/prompts/reply?label=production");
    expect(calls[0]?.headers.get("If-None-Match")).toBeNull();
  });

  test("serves a fresh entry without a request", async () => {
    clock = 0;
    const { calls, fetcher } = fakeFetch([promptReply(1, '"v1"')]);
    const c = client(fetcher);
    await c.prompts.get("reply");
    clock = 59_999;
    const again = await c.prompts.get("reply");
    expect(again.version).toBe(1);
    expect(calls).toHaveLength(1);
  });

  test("expires into a background refresh that revalidates and extends on 304", async () => {
    clock = 0;
    const { calls, fetcher } = fakeFetch([
      promptReply(1, '"v1"'),
      new Response(null, { status: 304, headers: { ETag: '"v1"' } }),
    ]);
    const c = client(fetcher);
    await c.prompts.get("reply");

    clock = 60_000;
    const stale = await c.prompts.get("reply");
    expect(stale.version).toBe(1);
    await c.prompts.settled();
    expect(calls).toHaveLength(2);
    expect(calls[1]?.headers.get("If-None-Match")).toBe('"v1"');

    // The 304 extended the entry, so this call is fresh and sends nothing.
    clock = 119_999;
    expect((await c.prompts.get("reply")).version).toBe(1);
    expect(calls).toHaveLength(2);
  });

  test("concurrent callers share one refresh", async () => {
    clock = 0;
    const { calls, fetcher } = fakeFetch([
      promptReply(1, '"v1"'),
      new Response(null, { status: 304, headers: { ETag: '"v1"' } }),
    ]);
    const c = client(fetcher);
    await c.prompts.get("reply");
    clock = 120_000;
    const [first, second] = await Promise.all([c.prompts.get("reply"), c.prompts.get("reply")]);
    expect(first.version).toBe(1);
    expect(second.version).toBe(1);
    await c.prompts.settled();
    expect(calls).toHaveLength(2);
  });

  test("an expired entry survives a failed refresh", async () => {
    clock = 0;
    const { fetcher } = fakeFetch([
      promptReply(1, '"v1"'),
      new Error("offline"),
      new Error("offline"),
    ]);
    const c = client(fetcher);
    await c.prompts.get("reply");
    clock = 60_000;
    expect((await c.prompts.get("reply")).version).toBe(1);
    await c.prompts.settled();
    clock = 200_000;
    const stale = await c.prompts.get("reply");
    expect(stale.version).toBe(1);
    expect(stale.isFallback).toBe(false);
  });

  test("throws the api error when nothing is cached and there is no fallback", async () => {
    clock = 0;
    const { fetcher } = fakeFetch([
      Response.json(
        { error: { code: "not_found", message: "Not found.", requestId: "r1" } },
        { status: 404 },
      ),
    ]);
    const error = await client(fetcher)
      .prompts.get("reply")
      .catch((e: unknown) => e);
    expect((error as { code: string }).code).toBe("not_found");
    expect((error as { status: number }).status).toBe(404);
  });

  test("uses the fallback when the first fetch fails", async () => {
    clock = 0;
    const { fetcher } = fakeFetch([new Error("offline")]);
    const prompt = await client(fetcher).prompts.get("reply", {
      fallback: { template: "Hi {{ name }}", config: { model: "gpt-4o-mini" } },
    });
    expect(prompt.isFallback).toBe(true);
    expect(prompt.version).toBeNull();
    expect(prompt.key).toBe("reply");
    expect(prompt.config).toEqual({ model: "gpt-4o-mini" });
    expect(prompt.variables).toEqual(["name"]);
    expect(prompt.render({ name: "Ada" })).toBe("Hi Ada");
  });

  test("render fails on a missing variable and names it", async () => {
    clock = 0;
    const { fetcher } = fakeFetch([promptReply(1, '"v1"')]);
    const prompt = await client(fetcher).prompts.get("reply");
    expect(() => prompt.render({})).toThrow(PromptRenderError);
    expect(() => prompt.render({})).toThrow(/name/);
  });

  test("renders a chat template and keeps every role", async () => {
    clock = 0;
    const { fetcher } = fakeFetch([
      promptReply(1, '"v1"', [
        { role: "system", content: "You help {{ name }}." },
        { role: "user", content: "{{ question }}" },
      ]),
    ]);
    const prompt = await client(fetcher).prompts.get("reply");
    expect(prompt.render({ name: "Ada", question: "Why?" })).toEqual([
      { role: "system", content: "You help Ada." },
      { role: "user", content: "Why?" },
    ]);
  });

  test("an exact version sends version and no label", async () => {
    clock = 0;
    const { calls, fetcher } = fakeFetch([promptReply(2, '"v2"')]);
    const prompt = await client(fetcher).prompts.get("reply", { version: 2 });
    expect(prompt.version).toBe(2);
    expect(calls[0]?.url).toBe("https://h.example/v1/projects/p1/prompts/reply?version=2");
  });

  test("the prompt attributes join the Hyperion attributes", () => {
    expect(HyperionAttributes.promptKey).toBe("hyperion.prompt.key");
    expect(HyperionAttributes.promptVersion).toBe("hyperion.prompt.version");
  });
});

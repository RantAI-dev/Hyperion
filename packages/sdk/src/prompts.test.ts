import { describe, expect, test } from "bun:test";
import { Hyperion } from "./client";
import { HyperionAttributes } from "./otel";
import { PromptRenderError, PromptSyntaxError, renderTemplate } from "./prompts";
import { fakeFetch } from "./testing";

interface ParityCase {
  template: string;
  vars: Record<string, unknown>;
  expected?: string;
  error?: string;
  name?: string;
  tsSkip?: string;
}

const parity = async (): Promise<ParityCase[]> => {
  const file = await Bun.file(new URL("../testdata/render-parity.json", import.meta.url)).json();
  return file.cases as ParityCase[];
};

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

describe("render parity with the server", () => {
  test("every shared case renders as the real renderer does", async () => {
    const cases = await parity();
    expect(cases.length).toBeGreaterThan(20);
    for (const item of cases) {
      if (item.tsSkip) continue;
      if (item.error === "missing") {
        const error = (() => {
          try {
            renderTemplate(item.template, item.vars);
          } catch (caught) {
            return caught;
          }
        })();
        expect(error).toBeInstanceOf(PromptRenderError);
        expect(String((error as Error).message)).toContain(item.name ?? "");
      } else {
        const actual = renderTemplate(item.template, item.vars);
        expect(actual).toBe(item.expected ?? "");
      }
    }
  });

  test("whole floats are the documented TypeScript limit", async () => {
    const cases = await parity();
    const skipped = cases.filter((item) => item.tsSkip);
    expect(skipped.length).toBe(3);
    // JavaScript parses 3.0 as 3; the server receives a float and prints 3.0.
    expect(renderTemplate("{{ ratio }}", { ratio: 3.0 })).toBe("3");
    expect(renderTemplate("{{ items }}", { items: [1.0, 2.5] })).toBe("[1, 2.5]");
  });
});

describe("unsupported template syntax", () => {
  test("a filter is rejected with its construct and position", () => {
    const error = (() => {
      try {
        renderTemplate("Hello {{ name | upper }}", { name: "ada" });
      } catch (caught) {
        return caught;
      }
    })();
    expect(error).toBeInstanceOf(PromptSyntaxError);
    expect((error as PromptSyntaxError).construct).toBe("| filter");
    expect((error as PromptSyntaxError).position).toBe(14);
    expect((error as PromptSyntaxError).message).toContain('"| filter"');
    expect((error as PromptSyntaxError).message).toContain("position 14");
    expect((error as PromptSyntaxError).message).toContain("Jinja");
  });

  test("a block, a comment, whitespace control, indexing and an expression are rejected", () => {
    const rejects = (template: string, construct: string, position: number) => {
      const error = (() => {
        try {
          renderTemplate(template, { name: "ada", items: ["a"], flag: true });
        } catch (caught) {
          return caught;
        }
      })();
      expect(error).toBeInstanceOf(PromptSyntaxError);
      expect((error as PromptSyntaxError).construct).toBe(construct);
      expect((error as PromptSyntaxError).position).toBe(position);
    };
    rejects("{% if flag %}yes{% endif %}", "{% block", 0);
    rejects("{# a note #}hi", "{# comment", 0);
    rejects("a {{- name -}} b", "{{- whitespace control", 2);
    rejects("{{ items[0] }}", "[…] indexing", 8);
    rejects("{{ 3.0 }}", "expression", 0);
  });

  test("a chat template names the message with the unsupported construct", () => {
    const error = (() => {
      try {
        renderTemplate(
          [
            { role: "system", content: "You help {{ name }}." },
            { role: "user", content: "{{ question | upper }}" },
          ],
          { name: "ada", question: "why" },
        );
      } catch (caught) {
        return caught;
      }
    })();
    expect(error).toBeInstanceOf(PromptSyntaxError);
    expect((error as PromptSyntaxError).messageIndex).toBe(1);
    expect((error as PromptSyntaxError).message).toContain("in message 1");
  });

  test("a fetched prompt says whether it is renderable", async () => {
    clock = 0;
    const { fetcher } = fakeFetch([
      promptReply(1, '"v1"', "Hello {{ name | upper }}"),
      promptReply(2, '"v2"', "Hello {{ name }}"),
    ]);
    const c = client(fetcher);
    const filtered = await c.prompts.get("reply");
    expect(filtered.isRenderable).toBe(false);
    expect(() => filtered.render({ name: "ada" })).toThrow(PromptSyntaxError);
    const plain = await c.prompts.get("reply", { version: 2 });
    expect(plain.isRenderable).toBe(true);
    expect(plain.render({ name: "ada" })).toBe("Hello ada");
  });
});

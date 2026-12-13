# @hyperion/sdk

TypeScript client for Hyperion. No runtime dependencies; runs on Node 18+, Bun, Deno and edge runtimes.

## Install

Not on npm yet. The package is TypeScript source, so Bun runs it directly and Node needs a bundler.
From a clone of the repository:

```bash
bun add ./path/to/Hyperion/packages/sdk
```

## Record each agent version and gate on it

```ts
import { Hyperion } from "@hyperion/sdk";

const hyperion = new Hyperion(); // HYPERION_URL, HYPERION_API_KEY, HYPERION_PROJECT

const { runs } = await hyperion.targets.publishVersion("support-bot", {
  label: "prompt: escalation rules",
  model: "gpt-5-mini",
  changeKinds: ["prompt_change"],
});
for (const run of runs) {
  await hyperion.runs.wait(run.id);
  const outcome = await hyperion.gate({ runId: run.id });
  if (!outcome.isPassed) process.exitCode = 1;
}
```

## Send traces

Point any OpenTelemetry OTLP/HTTP exporter at Hyperion and tag the root span of each turn:

```ts
import { HyperionAttributes, otlpExporterConfig } from "@hyperion/sdk";

const exporter = new OTLPTraceExporter(otlpExporterConfig({ baseUrl, apiKey })); // key with `ingest`
span.setAttribute(HyperionAttributes.targetKey, "support-bot");
span.setAttribute(HyperionAttributes.sessionId, conversationId);
```

## Use a prompt in your app

Fetch the version a label points at and render it; the template comes from the prompt editor:

```ts
const prompt = await hyperion.prompts.get("support-reply"); // the `production` label
const text = prompt.render({ name: user.name, question: message });

span.setAttribute(HyperionAttributes.promptKey, prompt.key);
span.setAttribute(HyperionAttributes.promptVersion, prompt.version!);
```

Options: `{ label = "production", version, cacheTtlMs = 60_000, fallback }`. A fresh entry answers without a
request; an expired one answers at once and refreshes in the background with `If-None-Match`. When the fetch fails
and nothing is cached, `fallback: { template, config? }` is returned with `isFallback: true` and `version: null`;
with no fallback the `HyperionError` is thrown. `render` takes the same `{{ name }}` variables the editor scans and
throws `PromptRenderError` naming a variable you did not pass. A chat template renders to `[{ role, content }]`.

`render` supports exactly `{{ name }}` and `{{ a.b }}` (optional inner whitespace). A filter, a `{% %}` block, a
`{# #}` comment, `{{-`/`-}}` whitespace control, indexing or any other expression throws `PromptSyntaxError` naming
the construct and its position instead of returning the text unchanged; check `prompt.isRenderable` before relying
on `render`, or render that prompt on the server (the playground) or with a Jinja engine. Value formatting matches
the server's renderer — `null` is empty, booleans are `true`/`false`, and lists and objects print Python-style
(`[1, 2]`, `{'a': 1}`). The shared cases live in `testdata/render-parity.json`, which the server's test also reads.
One limit: JavaScript has no float/integer distinction, so a whole float stored as `3.0` prints as `3`.

## Embed views in your product

Sign a short-lived token on your server, then render `<hyperion-agent-quality>` and friends:

```ts
import { signEmbedToken } from "@hyperion/sdk";

const token = await signEmbedToken({
  secret: process.env.HYPERION_EMBED_SECRET!,
  keyId: process.env.HYPERION_EMBED_KEY_ID!,
  org, project, target: agentId,
  views: ["agent_quality", "run_diff"],
  permissions: ["read", "feedback"],
  subject: user.id,
});
```

Errors are `HyperionError` with `status` and `code` (a row of the server's error table); branch on `code`.

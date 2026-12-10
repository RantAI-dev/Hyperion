# @hyperion/sdk

TypeScript client for Hyperion. No runtime dependencies; runs on Node 18+, Bun, Deno and edge runtimes.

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

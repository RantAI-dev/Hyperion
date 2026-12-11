# Vercel AI SDK 7

AI SDK 7 puts telemetry in a separate `@ai-sdk/otel` package and records the OpenTelemetry GenAI
attributes (`gen_ai.*`), not the older `ai.*` names. This is what a new install gets today. The
program in `examples/integrations/vercel-ai-sdk-7/index.ts` produced the recorded fixture.

```bash
npm ci --prefix examples/integrations/vercel-ai-sdk-7
```

## Exporter

```ts
import { OpenTelemetry } from "@ai-sdk/otel";
import { OTLPTraceExporter } from "@opentelemetry/exporter-trace-otlp-http";
import { resourceFromAttributes } from "@opentelemetry/resources";
import { NodeSDK } from "@opentelemetry/sdk-node";
import { registerTelemetry } from "ai";

const sdk = new NodeSDK({
  resource: resourceFromAttributes({
    "service.name": "support-agent",
    "hyperion.target.key": "support-bot",
    "hyperion.target.version": 3,
    "hyperion.session.id": "demo-session-1",
    "hyperion.user.id": "demo-user-1",
  }),
  traceExporter: new OTLPTraceExporter({
    url: "https://hyperion.example.com/otlp/v1/traces",
    headers: { Authorization: `Bearer ${process.env.HYPERION_INGEST_KEY}` },
  }),
});
sdk.start();
registerTelemetry(new OpenTelemetry());
```

Enable it per call:

```ts
const result = await generateText({
  model: openai("gpt-4o-mini"),
  prompt: question,
  tools: { get_order_status },
  stopWhen: stepCountIs(3),
  telemetry: { isEnabled: true, functionId: "support-agent" },
});
```

## Session, end user, agent key and version

AI SDK 7 has no telemetry metadata option, so the ids above are resource attributes. A
process-wide value is right for a service with one session per process; for many sessions, set
`hyperion.session.id` and `hyperion.user.id` on the span your request handler opens (the optional
section below). `hyperion.target.key` and `hyperion.target.version` are resource attributes too.

## In Hyperion

`invoke_agent gpt-4o-mini` (root) → two `step` spans → two `chat gpt-4o-mini` spans with
`gen_ai.provider.name`, `gen_ai.request.model`, `gen_ai.usage.input_tokens`/`output_tokens` and
`gen_ai.input.messages`, plus `execute_tool get_order_status` with
`gen_ai.tool.call.arguments`/`.result`. Hyperion names the tool span `get_order_status` and totals
84/14 tokens. The root's messages give the trace its question and answer.

## Optional: name the turn

For per-request ids and a named root, open a span in your handler:

```ts
await tracer.startActiveSpan("support-turn", async (span) => {
  span.setAttribute("hyperion.session.id", sessionId);
  span.setAttribute("hyperion.user.id", userId);
  const result = await generateText(/* … */);
  span.end();
});
```

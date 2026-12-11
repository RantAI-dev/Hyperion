# Vercel AI SDK (TypeScript)

The AI SDK has OpenTelemetry telemetry built in. In AI SDK 5, `experimental_telemetry` records
`ai.*` spans through the global OpenTelemetry provider. The program in
`examples/integrations/vercel-ai-sdk/index.ts` produced the recorded fixture.

```bash
npm ci --prefix examples/integrations/vercel-ai-sdk
```

## Exporter

```ts
import { OTLPTraceExporter } from "@opentelemetry/exporter-trace-otlp-http";
import { resourceFromAttributes } from "@opentelemetry/resources";
import { NodeSDK } from "@opentelemetry/sdk-node";

const sdk = new NodeSDK({
  resource: resourceFromAttributes({
    "service.name": "support-agent",
    "hyperion.target.key": "support-bot",
    "hyperion.target.version": 3,
  }),
  traceExporter: new OTLPTraceExporter({
    url: "https://hyperion.example.com/otlp/v1/traces",
    headers: { Authorization: `Bearer ${process.env.HYPERION_INGEST_KEY}` },
  }),
});
sdk.start();
```

Enable it per call:

```ts
const result = await generateText({
  model: openai("gpt-4o-mini"),
  prompt: question,
  tools: { get_order_status },
  stopWhen: stepCountIs(3),
  experimental_telemetry: { isEnabled: true, functionId: "support-agent" },
});
```

Leave `stopWhen` at more than one step, or the SDK stops after the tool call and never sends the
tool result back for the final answer.

## Session, end user, agent key and version

The AI SDK has no session field on the span, but `experimental_telemetry.metadata` writes
`ai.telemetry.metadata.<key>` attributes, and Hyperion reads `sessionId` and `userId`:

```ts
experimental_telemetry: {
  isEnabled: true,
  functionId: "support-agent",
  metadata: { sessionId: "demo-session-1", userId: "demo-user-1" },
},
```

`hyperion.target.key` and `hyperion.target.version` go on the resource, as above.

## In Hyperion

`ai.generateText` (root) → two `ai.generateText.doGenerate` spans with `ai.model.id`,
`ai.model.provider`, `ai.usage.promptTokens`/`completionTokens` and `ai.prompt.messages`, plus the
`ai.toolCall` span with `ai.toolCall.name`, `.args` and `.result`. Hyperion names the tool span
`get_order_status` and totals 84/14 tokens. The root's `ai.prompt` and `ai.response.text` give the
trace its question and answer.

AI SDK 7 moved telemetry to `@ai-sdk/otel` and the GenAI attributes; see
[vercel-ai-sdk-7.md](vercel-ai-sdk-7.md) for that version. Pin 5 if you need the `ai.*` names
above.

## Optional: name the turn

A wrapper span is only for a named turn; the root already carries the text.

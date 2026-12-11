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

The AI SDK has no session or end-user field. Wrap the call in an application span, which also
carries the turn's text:

```ts
const tracer = trace.getTracer("support-agent");
await tracer.startActiveSpan("support-turn", async (span) => {
  span.setAttribute("hyperion.session.id", "demo-session-1");
  span.setAttribute("hyperion.user.id", "demo-user-1");
  span.setAttribute("hyperion.input", question);
  const result = await generateText(/* … */);
  span.setAttribute("hyperion.output", result.text);
  span.end();
});
```

`hyperion.target.key` and `hyperion.target.version` go on the resource, as above.

## In Hyperion

`support-turn` (root) → `ai.generateText` → two `ai.generateText.doGenerate` spans with
`ai.model.id`, `ai.model.provider`, `ai.usage.promptTokens`/`completionTokens` and
`ai.prompt.messages`, plus the `ai.toolCall` span with `ai.toolCall.name`, `.args` and `.result`.
Hyperion names the tool span `get_order_status` and totals 84/14 tokens.

AI SDK 7 moved this to `@ai-sdk/otel` and the GenAI attributes; pin 5 if you need the `ai.*`
names above. The GenAI names work in Hyperion too, so upgrading is safe; the attribute names in
your dashboards change.

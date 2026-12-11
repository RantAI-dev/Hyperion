# Vercel AI SDK (TypeScript), `experimental_telemetry`

A `generateText` call with one tool and `stepCountIs(3)`, so the model can call the tool and then
answer.

Recorded 2026-12-11 with Node 26.13.0, `ai==5.0.298`, `@ai-sdk/openai==2.0.145`,
`@opentelemetry/sdk-node==0.302.0`, `@opentelemetry/exporter-trace-otlp-http==0.302.0` and
`@opentelemetry/api==1.10.0` against `examples/integrations/mock-openai`. The fixture is
`rust/crates/hyperion-ingest/tests/fixtures/vercel-ai-sdk.json`, captured with
`python3 ../../capture/capture.py /tmp/capture` while this program ran.

AI SDK 7 moved telemetry to the separate `@ai-sdk/otel` package and switched to the GenAI
attributes. This example pins 5 because its built-in `experimental_telemetry` emits the `ai.*`
attributes (`ai.prompt.messages`, `ai.usage.*`, `ai.toolCall.*`) that Hyperion reads.

## Run

```bash
npm ci
python3 ../../mock-openai/server.py &                     # scripted model, no keys
export OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces
# with a real Hyperion: https://<host>/otlp/v1/traces
export HYPERION_INGEST_KEY=hyp_sk_...                     # a project key with the ingest scope
npm start
```

`package-lock.json` is the lock; `npm ci` installs exactly it.

## What the trace looks like

`ai.generateText` is the root model span; two `ai.generateText.doGenerate` children are the model
calls with `ai.model.id`, `ai.model.provider`, `ai.usage.promptTokens`/`completionTokens` and
`ai.prompt.messages`. `ai.toolCall` is the tool span with `ai.toolCall.name`, `.args` and
`.result`; Hyperion names it `get_order_status`. `experimental_telemetry.metadata` writes
`ai.telemetry.metadata.sessionId` and `ai.telemetry.metadata.userId`, which Hyperion reads as the
session and end user; `ai.generateText` is the trace root with the prompt and answer.

# Vercel AI SDK 7, `@ai-sdk/otel`

A `generateText` call with one tool and `stopWhen: stepCountIs(3)`, using the telemetry integration
that AI SDK 7 moved to a separate package.

Recorded 2026-12-11 with Node 26.13.0, `ai==7.1.4`, `@ai-sdk/openai==4.0.133`,
`@ai-sdk/otel==1.0.195`, `@opentelemetry/sdk-node==0.302.0`,
`@opentelemetry/exporter-trace-otlp-http==0.302.0` and `@opentelemetry/api==1.10.0` against
`examples/integrations/mock-openai`. The fixture is
`rust/crates/hyperion-ingest/tests/fixtures/vercel-ai-sdk-7.json`, captured with
`python3 ../../capture/capture.py /tmp/capture` while this program ran.

AI SDK 7's integration records the OpenTelemetry GenAI attributes (`gen_ai.input.messages`,
`gen_ai.usage.*`, `gen_ai.tool.call.*`) rather than the `ai.*` names AI SDK 5 used. A new install
today gets this one.

## Run

```bash
npm ci
python3 ../../mock-openai/server.py &
export OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces
# with a real Hyperion: https://<host>/otlp/v1/traces
export HYPERION_INGEST_KEY=hyp_sk_...
npm start
```

`package-lock.json` is the lock; `npm ci` installs exactly it.

## What the trace looks like

`invoke_agent gpt-4o-mini` is the root, with two `step` spans, two `chat gpt-4o-mini` client spans
(`gen_ai.provider.name`, `gen_ai.request.model`, `gen_ai.usage.*`, `gen_ai.input.messages`) and
`execute_tool get_order_status` with `gen_ai.tool.call.arguments` / `.result`. There is no metadata
option on the telemetry object in 7, so the session and user ids are `hyperion.*` resource
attributes. The trace totals 84/14 tokens.

# Pydantic AI, built-in OpenTelemetry instrumentation

An `Agent` over `OpenAIResponsesModel` with one `tool_plain`, run with `conversation_id`.

Recorded 2026-12-11 with Python 3.13.18, `pydantic-ai==2.80.0`,
`opentelemetry-sdk==1.45.3` and `opentelemetry-exporter-otlp-proto-http==1.45.3` against
`examples/integrations/mock-openai`. The fixture is
`rust/crates/hyperion-ingest/tests/fixtures/pydantic-ai.pb`, captured with
`python3 ../../capture/capture.py /tmp/capture` while this program ran.

## Run

```bash
python3 -m venv .venv && . .venv/bin/activate
pip install -r requirements.txt
python3 ../../mock-openai/server.py &
export OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces
# with a real Hyperion: https://<host>/otlp/v1/traces
export HYPERION_INGEST_KEY=hyp_sk_...
python3 agent.py
```

`requirements.txt` is the compiled lock (`uv pip compile requirements.in -o requirements.txt`).
`Agent.instrument_all()` turns on the built-in GenAI spans; no extra instrumentor is needed.

## What the trace looks like

`invoke_agent agent` wraps two `chat gpt-4o-mini` client spans with `gen_ai.provider.name`,
`gen_ai.request.model`, `gen_ai.usage.input_tokens`/`output_tokens` and
`gen_ai.input.messages`/`gen_ai.output.messages`. The tool is `get_order_status` (the producer
names the span `execute_tool get_order_status`). `conversation_id="demo-session-1"` becomes
`gen_ai.conversation.id`; a span processor sets `hyperion.user.id`, because Pydantic AI has no
end-user field. Hyperion derives the trace question and answer from the two model calls.

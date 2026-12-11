# OpenAI Python client, official GenAI instrumentation

One agent loop over `chat.completions`: the model asks for `get_order_status`, the program runs
it inside its own span, sends the result back, and prints the answer.

Recorded 2026-12-11 with Python 3.13.18, `openai==3.66.0`,
`opentelemetry-instrumentation-openai-v2==2.4b0`, `opentelemetry-sdk==1.46.1` and
`opentelemetry-exporter-otlp-proto-http==1.46.1`, against `examples/integrations/mock-openai`.
The fixture is `rust/crates/hyperion-ingest/tests/fixtures/openai-python.pb`, written by
`python3 ../../capture/capture.py /tmp/capture` while this program ran.

## Run

```bash
python3 -m venv .venv && . .venv/bin/activate
pip install -r requirements.txt
python3 ../../mock-openai/server.py &                     # scripted model, no keys
export OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces
# with a real Hyperion: export OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=https://<host>/otlp/v1/traces
export HYPERION_INGEST_KEY=hyp_sk_...                     # a project key with the ingest scope
python3 agent.py
```

`requirements.in` names the direct dependencies; `requirements.txt` is the compiled lock
(`uv pip compile requirements.in -o requirements.txt`). `httpx` and
`opentelemetry-util-genai==1.1b0` are pinned because the instrumentor imports them but does not
declare them, and its newest `util-genai` no longer has the import path it uses.

## What the trace looks like

The program attaches a non-recording context so the two `chat gpt-4o-mini` calls share one trace
without exporting a wrapper span. Hyperion derives the trace input from the first call's user
message and the output from the second call's assistant message. Each chat span has the model, provider and 42/7 tokens (and message
text when `OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT=SPAN_ONLY`); the
`get_order_status` child has the arguments and result. The demo is 4 spans, 84 input and 14 output
tokens.

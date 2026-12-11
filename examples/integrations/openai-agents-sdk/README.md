# OpenAI Agents SDK, OpenInference instrumentor

One `Agent` with the `get_order_status` tool, run by `Runner.run`; the SDK calls the mock Responses
API, executes the tool and answers.

Recorded 2026-12-11 with Python 3.13.18, `openai-agents==0.27.0`,
`openinference-instrumentation-openai-agents==2.9.1` and `openinference-instrumentation==0.1.85`
against `examples/integrations/mock-openai`. The fixture is
`rust/crates/hyperion-ingest/tests/fixtures/openai-agents-sdk.pb`, captured with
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

## What the trace looks like

OpenInference records the agent as `Agent workflow` → `support-agent` → `turn` → `response`; the
two `response` spans are `LLM` with `llm.model_name`, `llm.system`, 42/7 tokens and
`llm.input_messages.*`. The tool is a `TOOL` span named `get_order_status` with `input.value` and
`output.value`. The SDK has no session or end-user trace field, so a span processor puts
`hyperion.session.id` and `hyperion.user.id` on every span; Hyperion derives the trace text from
the earliest response's user message and the latest response's answer.

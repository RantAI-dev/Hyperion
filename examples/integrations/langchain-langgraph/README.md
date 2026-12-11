# LangChain + LangGraph, OpenInference instrumentor

A LangGraph agent built with `langchain.agents.create_agent`, a `ChatOpenAI` model and the
`get_order_status` tool.

Recorded 2026-12-11 with Python 3.13.18, `langchain==1.6.0`, `langchain-openai==1.8.8`,
`langgraph==1.3.2` and `openinference-instrumentation-langchain==0.1.92` against
`examples/integrations/mock-openai`. The fixture is
`rust/crates/hyperion-ingest/tests/fixtures/langchain-langgraph.pb`, captured with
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

`session_id` in the run metadata becomes OpenInference's `session.id` on every span, so the session
is set the framework's way; LangChain has no end-user field, so `hyperion.user.id` is added by a
span processor. The `support-agent` graph span is the root agent; its two `ChatOpenAI` spans are
`LLM` with `llm.model_name`, `llm.provider`, 42/7 tokens and `llm.input_messages.*`; the
`get_order_status` span is `TOOL` with `input.value` and `output.value`. Hyperion reads the
question from the root's message document and the answer from the latest model call.

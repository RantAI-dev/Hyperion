# LlamaIndex, OpenInference instrumentor

A `FunctionAgent` over `OpenAI` with one `FunctionTool`, answering the order question.

Recorded 2026-12-11 with Python 3.13.18, `llama-index==0.14.26`,
`llama-index-llms-openai==0.9.1` and `openinference-instrumentation-llama-index==4.7.13` against
`examples/integrations/mock-openai`. The fixture is
`rust/crates/hyperion-ingest/tests/fixtures/llamaindex.pb`, captured with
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

The workflow emits many `CHAIN` spans around two `OpenAI.astream_chat` calls; those are `LLM` with
`llm.model_name`, `llm.provider`, 42/7 tokens and `llm.input_messages.*`. `FunctionTool.acall` is a
`TOOL` span whose `tool.name` is `get_order_status`; Hyperion names the span for the tool, and
`input.value` / `output.value` hold the arguments and the result. LlamaIndex has no session or
end-user field, so a span processor sets `hyperion.session.id` and `hyperion.user.id`. Its workflow
state is written as Python object text, which Hyperion never uses as trace text; the question and
answer come from the model calls.

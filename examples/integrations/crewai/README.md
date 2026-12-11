# CrewAI, OpenInference instrumentor

A one-agent, one-task crew with a `@tool` and an `LLM` pointed at the mock server.

Recorded 2026-12-11 with Python 3.13.18, `crewai==1.15.51` and
`openinference-instrumentation-crewai==1.1.32` against `examples/integrations/mock-openai`. The
fixture is `rust/crates/hyperion-ingest/tests/fixtures/crewai.pb`, captured with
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

The instrumentor's default mode wraps crews and tools but not model calls, so this example passes
`use_event_listener=True`; that is what adds the two `gpt-4o-mini.llm_call` spans with
`llm.model_name`, `llm.token_count.*` and `llm.input_messages.*`. The event listener sends no
provider, so a span processor adds `llm.provider` on those spans. `get_order_status.run` is the
`TOOL` span; Hyperion names it `get_order_status`. CrewAI has no session or end-user field, so a
span processor sets `hyperion.session.id` and `hyperion.user.id`. The `crew.kickoff` root holds the
final answer; the question comes from the earliest agent/model span.

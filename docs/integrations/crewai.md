# CrewAI

`openinference-instrumentation-crewai` records crews, tasks, agents, tools and, with its event
listener, each model call. The program in `examples/integrations/crewai/agent.py` produced the
recorded fixture.

```bash
pip install -r examples/integrations/crewai/requirements.txt
```

## Exporter

```python
from openinference.instrumentation.crewai import CrewAIInstrumentor
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor

provider = TracerProvider(
    resource=Resource.create(
        {
            "service.name": "support-agent",
            "hyperion.target.key": "support-bot",
            "hyperion.target.version": 3,
        }
    )
)
provider.add_span_processor(
    BatchSpanProcessor(
        OTLPSpanExporter(
            endpoint="https://hyperion.example.com/otlp/v1/traces",
            headers={"Authorization": f"Bearer {os.environ['HYPERION_INGEST_KEY']}"},
        )
    )
)
trace.set_tracer_provider(provider)
# The default wraps crews and tools but not model calls. The event listener adds the LLM spans.
CrewAIInstrumentor().instrument(tracer_provider=provider, use_event_listener=True)
```

## Session, end user, agent key and version

CrewAI has no session or end-user trace field. A span processor sets `hyperion.session.id` and
`hyperion.user.id`; a `support-turn` wrapper span carries the question and answer:

```python
with tracer.start_as_current_span("support-turn") as turn:
    turn.set_attribute("hyperion.input", question)
    result = crew.kickoff()
    turn.set_attribute("hyperion.output", str(result))
```

CrewAI's event listener records the model and token counts but not the provider. If you know it,
set `llm.provider` on the model-call spans in the same processor (the example checks for
`llm_call` in the span name), or leave the provider unknown; the trace still has the model and
tokens. `hyperion.target.key` and `hyperion.target.version` go on the resource, as above.

## In Hyperion

`support-turn` (root) → `crew.kickoff` → the agent span → two `gpt-4o-mini.llm_call` LLM spans
with `llm.model_name`, `llm.provider`, 42/7 tokens and `llm.input_messages.*`, plus the
`get_order_status.run` TOOL span. Hyperion names the tool span `get_order_status` from `tool.name`
and keeps `input.value` / `output.value`. The trace totals 84/14 tokens.

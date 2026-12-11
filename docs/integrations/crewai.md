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
`hyperion.user.id`; it also sets `llm.provider` on model-call spans, because the event listener
records the model and tokens but not the provider:

```python
class DemoIdentity(SpanProcessor):
    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.session.id", "demo-session-1")
        span.set_attribute("hyperion.user.id", "demo-user-1")
        if "llm_call" in span.name:
            span.set_attribute("llm.provider", "openai")

provider.add_span_processor(DemoIdentity())
```

If you leave the provider off, the trace still has the model and tokens.
`hyperion.target.key` and `hyperion.target.version` go on the resource, as above.

## In Hyperion

`crew.kickoff` (root) → the agent span → two `gpt-4o-mini.llm_call` LLM spans with
`llm.model_name`, `llm.provider`, 42/7 tokens and `llm.input_messages.*`, plus the
`get_order_status.run` TOOL span. Hyperion names the tool span `get_order_status` from `tool.name`
and keeps `input.value` / `output.value`. The answer comes from the root's final assistant message;
the question comes from the earliest agent span, so it includes CrewAI's task wrapper around
`Where is order A-1001?`. The trace totals 84/14 tokens.

## Optional: name the turn

A wrapper span is not needed; the question and answer are already filled in.

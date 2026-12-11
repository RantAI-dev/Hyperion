# Pydantic AI

Pydantic AI has OpenTelemetry built in: `Agent.instrument_all()` records genai-convention spans for
the agent, each model request and each tool. The program in
`examples/integrations/pydantic-ai/agent.py` produced the recorded fixture.

```bash
pip install -r examples/integrations/pydantic-ai/requirements.txt
```

## Exporter

```python
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor
from pydantic_ai import Agent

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
Agent.instrument_all()
```

## Session, end user, agent key and version

`conversation_id` is Pydantic AI's own session field and becomes `gen_ai.conversation.id`:

```python
result = await agent.run(question, conversation_id="demo-session-1")
```

There is no end-user field. Set `hyperion.user.id` with a span processor:

```python
from opentelemetry.sdk.trace import Span, SpanProcessor

class DemoUser(SpanProcessor):
    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.user.id", "demo-user-1")

provider.add_span_processor(DemoUser())
```

`hyperion.target.key` and `hyperion.target.version` go on the resource, as above.

## In Hyperion

`invoke_agent agent` (root) wraps two `chat gpt-4o-mini` CLIENT spans with
`gen_ai.provider.name`, `gen_ai.request.model`, `gen_ai.usage.input_tokens`/`output_tokens`, and
`gen_ai.input.messages`/`gen_ai.output.messages`. The tool is `get_order_status` (the producer
names the span `execute_tool get_order_status`) with `gen_ai.tool.call.arguments` and
`gen_ai.tool.call.result`. Hyperion takes the question and answer from the two model calls. The
trace totals 84/14 tokens.

## Optional: name the turn

A wrapper span is not needed; add one only if you want a named root.

# OpenAI Python client

The official GenAI instrumentor patches the client, so every chat or Responses call becomes a
client span with the GenAI attributes. The program in
`examples/integrations/openai-python/agent.py` is the copy that produced the recorded fixture.

```bash
pip install -r examples/integrations/openai-python/requirements.txt
```

## Exporter

```python
import os
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.instrumentation.openai_v2 import OpenAIInstrumentor
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor

provider = TracerProvider(
    resource=Resource.create(
        {
            "service.name": "support-agent",
            "hyperion.target.key": "support-bot",
            "hyperion.target.version": 3,
            "hyperion.environment": "production",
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
OpenAIInstrumentor().instrument(tracer_provider=provider)
```

Also set `OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT=SPAN_ONLY`; without it the spans carry
the model and token counts but not the message text.

## Session, end user, agent key and version

The OpenAI client has no session or user field. Put `hyperion.session.id` and `hyperion.user.id` on
a span processor, so every span, including the chat span that becomes the trace root, has them:

```python
from opentelemetry.sdk.trace import Span, SpanProcessor

class DemoIdentity(SpanProcessor):
    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.session.id", "demo-session-1")
        span.set_attribute("hyperion.user.id", "demo-user-1")

provider.add_span_processor(DemoIdentity())
```

`hyperion.target.key` and `hyperion.target.version` go on the resource, as above: they describe the
process, not one turn. Explicit `hyperion.*` always beats a convention.

## The tool call

The instrumentor records the model's request for a tool, not the tool's execution; the program
runs the tool, so it opens the span itself:

```python
with tracer.start_as_current_span("get_order_status") as tool:
    tool.set_attribute("gen_ai.operation.name", "execute_tool")
    tool.set_attribute("gen_ai.tool.name", call.function.name)
    tool.set_attribute("gen_ai.tool.call.arguments", call.function.arguments)
    result = get_order_status(json.loads(call.function.arguments)["orderId"])
    tool.set_attribute("gen_ai.tool.call.result", json.dumps(result))
```

## In Hyperion

Two client `chat gpt-4o-mini` spans (provider `openai`, 42/7 tokens each, message text) and a
`get_order_status` child with the arguments and result. Hyperion derives the question from the
first chat span and the answer from the second. The trace totals 84 input and 14 output tokens; a
price for `gpt-4o-mini` in the model price table turns that into `costMicroUsd`.

## Optional: name the turn

The program uses a non-recording context so the two chat calls share one trace without a wrapper
span. For a named root with explicit text, use a real span instead:

```python
with tracer.start_as_current_span("support-turn") as turn:
    turn.set_attribute("hyperion.input", question)
    # … the calls …
    turn.set_attribute("hyperion.output", answer)
```

The explicit values then win over anything derived.

# OpenAI Agents SDK

`openinference-instrumentation-openai-agents` records `Agent workflow`, the agent, each turn and
each model call, plus tool spans. The program in
`examples/integrations/openai-agents-sdk/agent.py` produced the recorded fixture.

```bash
pip install -r examples/integrations/openai-agents-sdk/requirements.txt
```

## Exporter

```python
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor
from openinference.instrumentation.openai_agents import OpenAIAgentsInstrumentor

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
OpenAIAgentsInstrumentor().instrument(tracer_provider=provider)
```

The SDK has its own optional trace upload to OpenAI; it is independent of the OpenTelemetry export
and can stay off when no OpenAI platform key is set.

## Session, end user, agent key and version

The Agents SDK has no session or end-user trace field, so a span processor puts
`hyperion.session.id` and `hyperion.user.id` on every span:

```python
from opentelemetry.sdk.trace import Span, SpanProcessor

class DemoIdentity(SpanProcessor):
    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.session.id", "demo-session-1")
        span.set_attribute("hyperion.user.id", "demo-user-1")

provider.add_span_processor(DemoIdentity())
```

`hyperion.target.key` and `hyperion.target.version` go on the resource, as above.

## In Hyperion

`Agent workflow` (root) → `support-agent` → `turn` → `response`. The two `response` spans are LLM
spans with `llm.model_name = gpt-4o-mini`, `llm.system = openai`, 42/7 tokens and
`llm.input_messages.*`; the tool is a `TOOL` span named `get_order_status` with its arguments in
`input.value` and the answer in `output.value`. Hyperion takes the question from the first
response and the answer from the last. The trace totals 84/14 tokens.

## Optional: name the turn

Wrap the run in a span if you want a named root and explicit text; it is not needed for the fields
above.

```python
with tracer.start_as_current_span("support-turn") as turn:
    turn.set_attribute("hyperion.input", question)
    result = await Runner.run(agent, question)
    turn.set_attribute("hyperion.output", result.final_output)
```

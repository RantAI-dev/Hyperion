# LangChain + LangGraph

`openinference-instrumentation-langchain` records LangGraph's graph and node spans, the LangChain
chat model spans and tool spans. The program in
`examples/integrations/langchain-langgraph/agent.py` produced the recorded fixture.

```bash
pip install -r examples/integrations/langchain-langgraph/requirements.txt
```

## Exporter

```python
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor
from openinference.instrumentation.langchain import LangChainInstrumentor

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
LangChainInstrumentor().instrument(tracer_provider=provider)
```

## Session, end user, agent key and version

LangChain's own way is the run metadata: `session_id` becomes OpenInference `session.id` on every
span. The program passes the same metadata the example does:

```python
result = agent.invoke(
    {"messages": [{"role": "user", "content": question}]},
    config={
        "configurable": {"thread_id": "demo-session-1"},
        "metadata": {"session_id": "demo-session-1", "user_id": "demo-user-1"},
    },
)
```

`user_id` in metadata is not a trace convention and Hyperion does not read it. A span processor
sets `hyperion.user.id`:

```python
from opentelemetry.sdk.trace import Span, SpanProcessor

class DemoUser(SpanProcessor):
    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.user.id", "demo-user-1")

provider.add_span_processor(DemoUser())
```

`hyperion.target.key` and `hyperion.target.version` belong on the resource, as above.

## In Hyperion

`support-agent` (root, AGENT) → the graph's node spans and two `ChatOpenAI` LLM spans with
`llm.model_name`, `llm.provider`, 42/7 tokens and `llm.input_messages.*`. The `get_order_status`
TOOL span carries `input.value` and `output.value`. Hyperion parses the root's message document for
the question and takes the answer from the final model call; the framework's serialized document is
never the trace text. The trace totals 84/14 tokens.

## Optional: name the turn

A wrapper span is only for a named turn; the question and answer are already filled in.

```python
with tracer.start_as_current_span("support-turn") as turn:
    turn.set_attribute("hyperion.input", question)
    result = agent.invoke(/* … */)
    turn.set_attribute("hyperion.output", result["messages"][-1].content)
```

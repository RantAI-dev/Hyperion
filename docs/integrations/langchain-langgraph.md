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
span.

```python
agent.invoke(
    {"messages": [{"role": "user", "content": question}]},
    config={
        "configurable": {"thread_id": "demo-session-1"},
        "metadata": {"session_id": "demo-session-1", "user_id": "demo-user-1"},
    },
)
```

`user_id` in metadata is not a trace convention and Hyperion does not read it. Set
`hyperion.user.id` with a span processor, or your app can set it on a wrapper span. The same holds
for the turn's text: a `support-turn` wrapper span with `hyperion.input` and `hyperion.output`
gives the trace a readable prompt and answer even though the graph root's `output.value` is a
serialized LangChain document.

`hyperion.target.key` and `hyperion.target.version` belong on the resource, as above.

## In Hyperion

`support-turn` (root) → `support-agent` (AGENT) → the graph's node spans and two `ChatOpenAI` LLM
spans with `llm.model_name`, `llm.provider`, 42/7 tokens and `llm.input_messages.*`. The
`get_order_status` TOOL span carries `input.value` and `output.value`. The trace totals 84/14
tokens.

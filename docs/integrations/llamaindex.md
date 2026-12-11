# LlamaIndex

`openinference-instrumentation-llama-index` records the workflow, its steps and the OpenAI calls.
The program in `examples/integrations/llamaindex/agent.py` produced the recorded fixture.

```bash
pip install -r examples/integrations/llamaindex/requirements.txt
```

## Exporter

```python
from openinference.instrumentation.llama_index import LlamaIndexInstrumentor
from opentelemetry.sdk.trace import TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry import trace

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
LlamaIndexInstrumentor().instrument(tracer_provider=provider)
```

## Session, end user, agent key and version

LlamaIndex has no session or end-user trace field. A span processor sets `hyperion.session.id` and
`hyperion.user.id` on every span; a `support-turn` wrapper span carries the question and answer:

```python
with tracer.start_as_current_span("support-turn") as turn:
    turn.set_attribute("hyperion.input", question)
    result = await agent.run(question)
    turn.set_attribute("hyperion.output", str(result))
```

`hyperion.target.key` and `hyperion.target.version` go on the resource, as above.

## In Hyperion

The workflow's `CHAIN` spans surround two `OpenAI.astream_chat` LLM spans with
`llm.model_name = gpt-4o-mini`, `llm.provider = openai`, 42/7 tokens and
`llm.input_messages.*`. `FunctionTool.acall` is a TOOL span; Hyperion names it `get_order_status`
from `tool.name` and keeps the arguments and result from `input.value` / `output.value`. The trace
totals 84/14 tokens.

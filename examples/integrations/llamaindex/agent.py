"""Trace a LlamaIndex FunctionAgent with the OpenInference instrumentor.

    python3 -m venv .venv && . .venv/bin/activate
    pip install -r requirements.txt
    python3 ../../mock-openai/server.py &
    OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces python3 agent.py

LlamaIndex has no session or end-user field on a trace, so the ids are set as ``hyperion.*`` span
attributes by a span processor.
"""

from __future__ import annotations

import asyncio
import os

from llama_index.core.agent.workflow import FunctionAgent
from llama_index.core.tools import FunctionTool
from llama_index.llms.openai import OpenAI
from openinference.instrumentation.llama_index import LlamaIndexInstrumentor
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import Span, SpanProcessor, TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor

QUESTION = "Where is order A-1001?"
SESSION_ID = "demo-session-1"
USER_ID = "demo-user-1"


class DemoIdentity(SpanProcessor):
    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.session.id", SESSION_ID)
        span.set_attribute("hyperion.user.id", USER_ID)


def tracing() -> TracerProvider:
    provider = TracerProvider(
        resource=Resource.create({"service.name": "hyperion-example-llamaindex"})
    )
    provider.add_span_processor(DemoIdentity())
    provider.add_span_processor(
        BatchSpanProcessor(
            OTLPSpanExporter(
                endpoint=os.environ.get(
                    "OTEL_EXPORTER_OTLP_TRACES_ENDPOINT",
                    "http://127.0.0.1:4318/v1/traces",
                ),
                headers={"Authorization": f"Bearer {os.environ.get('HYPERION_INGEST_KEY', '')}"},
            )
        )
    )
    trace.set_tracer_provider(provider)
    LlamaIndexInstrumentor().instrument(tracer_provider=provider)
    return provider


def get_order_status(orderId: str) -> str:
    """Look up one order's status."""
    return f"Order {orderId} has shipped and will arrive tomorrow."


async def main() -> None:
    provider = tracing()
    llm = OpenAI(
        model="gpt-4o-mini",
        api_base=os.environ.get("OPENAI_BASE_URL", "http://127.0.0.1:4010/v1"),
        api_key="sk-mock",
        temperature=0,
    )
    agent = FunctionAgent(
        tools=[FunctionTool.from_defaults(fn=get_order_status)],
        llm=llm,
        system_prompt="Answer the user's question with the order tool.",
    )
    tracer = trace.get_tracer("hyperion.example.llamaindex")
    with tracer.start_as_current_span("support-turn") as turn:
        turn.set_attribute("hyperion.input", QUESTION)
        result = await agent.run(QUESTION)
        answer = str(result)
        turn.set_attribute("hyperion.output", answer)
    print(answer)
    provider.shutdown()


if __name__ == "__main__":
    asyncio.run(main())

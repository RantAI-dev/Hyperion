"""Trace a LangGraph agent whose model calls run through LangChain.

    python3 -m venv .venv && . .venv/bin/activate
    pip install -r requirements.txt
    python3 ../../mock-openai/server.py &
    OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces python3 agent.py

OpenInference's LangChain instrumentor reads the run's ``session_id`` and ``user_id`` metadata
into ``session.id`` and ``user.id``, so this program passes them the framework's own way.
"""

from __future__ import annotations

import os

from langchain.agents import create_agent
from langchain_core.tools import tool
from langchain_openai import ChatOpenAI
from openinference.instrumentation.langchain import LangChainInstrumentor
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import Span, SpanProcessor, TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor

QUESTION = "Where is order A-1001?"
SESSION_ID = "demo-session-1"
USER_ID = "demo-user-1"


class DemoUser(SpanProcessor):
    """LangChain has no end-user field; the SDK's own metadata is not a trace convention."""

    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.user.id", USER_ID)


def tracing() -> TracerProvider:
    provider = TracerProvider(
        resource=Resource.create({"service.name": "hyperion-example-langgraph"})
    )
    provider.add_span_processor(DemoUser())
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
    LangChainInstrumentor().instrument(tracer_provider=provider)
    return provider


@tool
def get_order_status(orderId: str) -> str:
    """Look up one order's status."""
    return f"Order {orderId} has shipped and will arrive tomorrow."


def main() -> None:
    provider = tracing()
    model = ChatOpenAI(
        model="gpt-4o-mini",
        base_url=os.environ.get("OPENAI_BASE_URL", "http://127.0.0.1:4010/v1"),
        api_key="sk-mock",
        temperature=0,
    )
    agent = create_agent(model, [get_order_status], name="support-agent")
    tracer = trace.get_tracer("hyperion.example.langgraph")
    with tracer.start_as_current_span("support-turn") as turn:
        turn.set_attribute("hyperion.input", QUESTION)
        result = agent.invoke(
            {"messages": [{"role": "user", "content": QUESTION}]},
            config={
                "configurable": {"thread_id": SESSION_ID},
                "metadata": {"session_id": SESSION_ID, "user_id": USER_ID},
            },
        )
        turn.set_attribute("hyperion.output", result["messages"][-1].content)
    print(result["messages"][-1].content)
    provider.shutdown()


if __name__ == "__main__":
    main()

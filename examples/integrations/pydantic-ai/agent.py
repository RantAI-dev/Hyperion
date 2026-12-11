"""Trace a Pydantic AI agent with its built-in OpenTelemetry instrumentation.

    python3 -m venv .venv && . .venv/bin/activate
    pip install -r requirements.txt
    python3 ../../mock-openai/server.py &
    OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces python3 agent.py

Pydantic AI records the OpenTelemetry GenAI attributes. ``conversation_id`` is the framework's own
session field and becomes ``gen_ai.conversation.id``; it has no end-user field, so ``DemoUser``
sets ``hyperion.user.id``.
"""

from __future__ import annotations

import asyncio
import os

from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import Span, SpanProcessor, TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor
from pydantic_ai import Agent
from pydantic_ai.models.openai import OpenAIResponsesModel
from pydantic_ai.providers.openai import OpenAIProvider

QUESTION = "Where is order A-1001?"
SESSION_ID = "demo-session-1"
USER_ID = "demo-user-1"


class DemoUser(SpanProcessor):
    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.user.id", USER_ID)


def tracing() -> TracerProvider:
    provider = TracerProvider(
        resource=Resource.create({"service.name": "hyperion-example-pydantic-ai"})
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
    return provider


async def main() -> None:
    provider = tracing()
    Agent.instrument_all()
    model = OpenAIResponsesModel(
        "gpt-4o-mini",
        provider=OpenAIProvider(
            base_url=os.environ.get("OPENAI_BASE_URL", "http://127.0.0.1:4010/v1"),
            api_key="sk-mock",
        ),
    )
    agent = Agent(model, system_prompt="Answer the user's question with the order tool.")

    @agent.tool_plain
    def get_order_status(orderId: str) -> str:
        """Look up one order's status."""
        return f"Order {orderId} has shipped and will arrive tomorrow."

    tracer = trace.get_tracer("hyperion.example.pydantic_ai")
    with tracer.start_as_current_span("support-turn") as turn:
        turn.set_attribute("hyperion.input", QUESTION)
        result = await agent.run(QUESTION, conversation_id=SESSION_ID)
        turn.set_attribute("hyperion.output", result.output)
    print(result.output)
    provider.shutdown()


if __name__ == "__main__":
    asyncio.run(main())

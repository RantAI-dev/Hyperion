"""Trace the OpenAI Agents SDK with the OpenInference instrumentor.

    python3 -m venv .venv && . .venv/bin/activate
    pip install -r requirements.txt
    python3 ../../mock-openai/server.py &
    OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces python3 agent.py

The Agents SDK itself has no session or end-user field on a trace, so ``DemoIdentity`` stamps
``hyperion.session.id`` and ``hyperion.user.id`` on every span. The SDK's own tracing upload is
turned off: this example exports through OpenTelemetry only.
"""

from __future__ import annotations

import asyncio
import os

from agents import Agent, Runner, function_tool, set_default_openai_api
from agents import set_default_openai_client
from openai import AsyncOpenAI
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from openinference.instrumentation.openai_agents import OpenAIAgentsInstrumentor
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
        resource=Resource.create({"service.name": "hyperion-example-openai-agents"})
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
    OpenAIAgentsInstrumentor().instrument(tracer_provider=provider)
    return provider


@function_tool
def get_order_status(orderId: str) -> str:
    """Look up one order's status."""
    return f"Order {orderId} has shipped and will arrive tomorrow."


async def main() -> None:
    provider = tracing()
    set_default_openai_client(
        AsyncOpenAI(
            base_url=os.environ.get("OPENAI_BASE_URL", "http://127.0.0.1:4010/v1"),
            api_key="sk-mock",
        )
    )
    set_default_openai_api("responses")
    agent = Agent(
        name="support-agent",
        instructions="Answer the user's question with the order tool.",
        model="gpt-4o-mini",
        tools=[get_order_status],
    )
    tracer = trace.get_tracer("hyperion.example.openai_agents")
    with tracer.start_as_current_span("support-turn") as turn:
        turn.set_attribute("hyperion.input", QUESTION)
        result = await Runner.run(agent, QUESTION)
        turn.set_attribute("hyperion.output", result.final_output)
    print(result.final_output)
    provider.shutdown()


if __name__ == "__main__":
    asyncio.run(main())

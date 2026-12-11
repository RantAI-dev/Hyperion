"""Trace a CrewAI crew with the OpenInference instrumentor.

    python3 -m venv .venv && . .venv/bin/activate
    pip install -r requirements.txt
    python3 ../../mock-openai/server.py &
    OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces python3 agent.py

CrewAI has no session or end-user field on a trace, so the ids are set as ``hyperion.*`` span
attributes by a span processor.
"""

from __future__ import annotations

import os

from crewai import LLM, Agent, Crew, Process, Task
from crewai.tools import tool
from openinference.instrumentation.crewai import CrewAIInstrumentor
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import Span, SpanProcessor, TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor

QUESTION = "Where is order A-1001?"
SESSION_ID = "demo-session-1"
USER_ID = "demo-user-1"

os.environ.setdefault("CREWAI_DISABLE_TELEMETRY", "true")


class DemoIdentity(SpanProcessor):
    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.session.id", SESSION_ID)
        span.set_attribute("hyperion.user.id", USER_ID)
        # CrewAI's event listener records the model and tokens but no provider, so name it here.
        if "llm_call" in span.name:
            span.set_attribute("llm.provider", "openai")


def tracing() -> TracerProvider:
    provider = TracerProvider(
        resource=Resource.create({"service.name": "hyperion-example-crewai"})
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
    # CrewAI's default instrumentation wraps crews and tools but not model calls. The event
    # listener is the switch that also records each LLM call, with its model and token counts.
    CrewAIInstrumentor().instrument(tracer_provider=provider, use_event_listener=True)
    return provider


@tool("get_order_status")
def get_order_status(orderId: str) -> str:
    """Look up one order's status."""
    return f"Order {orderId} has shipped and will arrive tomorrow."


def main() -> None:
    provider = tracing()
    llm = LLM(
        model="openai/gpt-4o-mini",
        base_url=os.environ.get("OPENAI_BASE_URL", "http://127.0.0.1:4010/v1"),
        api_key="sk-mock",
        temperature=0,
    )
    agent = Agent(
        role="Support agent",
        goal="Answer the customer's order question.",
        backstory="You answer with the order tool.",
        llm=llm,
        tools=[get_order_status],
        verbose=False,
    )
    task = Task(
        description=QUESTION,
        expected_output="One sentence with the order's status.",
        agent=agent,
    )
    crew = Crew(agents=[agent], tasks=[task], process=Process.sequential, verbose=False)
    tracer = trace.get_tracer("hyperion.example.crewai")
    with tracer.start_as_current_span("support-turn") as turn:
        turn.set_attribute("hyperion.input", QUESTION)
        result = crew.kickoff()
        turn.set_attribute("hyperion.output", str(result))
    print(result)
    provider.shutdown()


if __name__ == "__main__":
    main()

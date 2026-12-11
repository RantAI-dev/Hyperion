"""Trace the OpenAI Python client with its official GenAI instrumentor.

One agent loop, one tool call, no network beyond the mock server:

    python3 -m venv .venv && . .venv/bin/activate
    pip install -r requirements.txt
    python3 ../../mock-openai/server.py &
    OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces python3 agent.py

``opentelemetry-instrumentation-openai-v2`` emits the OpenTelemetry GenAI attributes; the loop
below adds the parent span that carries the user's question and the final answer, and a child span
for the tool the model asked for.
"""

from __future__ import annotations

import json
import os
import secrets

from openai import OpenAI
from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.trace import NonRecordingSpan, SpanContext, TraceFlags
from opentelemetry.instrumentation.openai_v2 import OpenAIInstrumentor
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import Span, SpanProcessor, TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor

QUESTION = "Where is order A-1001?"
SESSION_ID = "demo-session-1"
USER_ID = "demo-user-1"


class DemoIdentity(SpanProcessor):
    """Stamp the session and end user on every span.

    The OpenAI client has no session concept, so this is the framework-free way: the ids become
    ``hyperion.session.id`` and ``hyperion.user.id`` span attributes, which Hyperion reads first.
    """

    def on_start(self, span: Span, parent_context: object = None) -> None:
        span.set_attribute("hyperion.session.id", SESSION_ID)
        span.set_attribute("hyperion.user.id", USER_ID)


def tracing() -> TracerProvider:
    # The GenAI instrumentor records message content only when asked; without this the chat spans
    # carry the model and token counts but no text.
    os.environ.setdefault("OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT", "SPAN_ONLY")
    provider = TracerProvider(
        resource=Resource.create({"service.name": "hyperion-example-openai-python"})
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
    OpenAIInstrumentor().instrument(tracer_provider=provider)
    return provider


def get_order_status(order_id: str) -> dict[str, str]:
    return {"orderId": order_id, "status": "shipped", "delivery": "tomorrow"}


def main() -> None:
    provider = tracing()
    client = OpenAI(
        base_url=os.environ.get("OPENAI_BASE_URL", "http://127.0.0.1:4010/v1"),
        api_key="sk-mock",
    )
    tracer = trace.get_tracer("hyperion.example.openai")
    messages: list[dict[str, object]] = [{"role": "user", "content": QUESTION}]
    tools = [
        {
            "type": "function",
            "function": {
                "name": "get_order_status",
                "description": "Look up one order's status.",
                "parameters": {
                    "type": "object",
                    "properties": {"orderId": {"type": "string"}},
                    "required": ["orderId"],
                },
            },
        }
    ]

    # The instrumentor makes each chat call a root of its own unless there is a parent context.
    # A non-recording context keeps both calls in one trace without exporting a wrapper span.
    context = NonRecordingSpan(
        SpanContext(
            trace_id=int.from_bytes(secrets.token_bytes(16), "big") or 1,
            span_id=int.from_bytes(secrets.token_bytes(8), "big") or 1,
            is_remote=False,
            trace_flags=TraceFlags(TraceFlags.SAMPLED),
        )
    )
    with trace.use_span(context, end_on_exit=False):
        first = client.chat.completions.create(
            model="gpt-4o-mini", messages=messages, tools=tools
        )
        call = first.choices[0].message.tool_calls[0]
        arguments = call.function.arguments
        with tracer.start_as_current_span("get_order_status") as tool:
            tool.set_attribute("gen_ai.operation.name", "execute_tool")
            tool.set_attribute("gen_ai.tool.name", call.function.name)
            tool.set_attribute("gen_ai.tool.call.arguments", arguments)
            result = get_order_status(json.loads(arguments)["orderId"])
            tool.set_attribute("gen_ai.tool.call.result", json.dumps(result))

        messages.append(first.choices[0].message.model_dump(exclude_none=True))
        messages.append(
            {
                "role": "tool",
                "tool_call_id": call.id,
                "content": json.dumps(result),
            }
        )
        second = client.chat.completions.create(model="gpt-4o-mini", messages=messages)
        answer = second.choices[0].message.content or ""
        print(answer)

    provider.shutdown()


if __name__ == "__main__":
    main()

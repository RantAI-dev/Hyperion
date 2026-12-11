/**
 * The frameworks with a recorded export and an ingest test (docs/integrations/). Each snippet is the
 * docs page's code with this server's endpoint filled in; change one only together with its page.
 */
export type Language = "python" | "typescript";

export interface Framework {
  id: string;
  name: string;
  /** What records the spans: an instrumentor package, or the framework itself. */
  via: string;
  language: Language;
  install: string;
  /** A setting without which the spans carry no message text, or `null`. */
  env: string | null;
  exporter: (endpoint: string) => string;
  identity: string;
  /** The page under docs/integrations/. */
  doc: string;
}

const OTEL_PY = "opentelemetry-sdk opentelemetry-exporter-otlp-proto-http";

function pythonExporter(imports: string, instrument: string) {
  return (endpoint: string) => `import os

from opentelemetry import trace
from opentelemetry.exporter.otlp.proto.http.trace_exporter import OTLPSpanExporter
from opentelemetry.sdk.resources import Resource
from opentelemetry.sdk.trace import TracerProvider
from opentelemetry.sdk.trace.export import BatchSpanProcessor
${imports}

provider = TracerProvider(
    resource=Resource.create(
        {
            "service.name": "support-agent",
            # The agent's key in Hyperion, and the version this deploy runs.
            "hyperion.target.key": "support-bot",
            "hyperion.target.version": 1,
        }
    )
)
provider.add_span_processor(
    BatchSpanProcessor(
        OTLPSpanExporter(
            endpoint="${endpoint}",
            headers={"Authorization": f"Bearer {os.environ['HYPERION_INGEST_KEY']}"},
        )
    )
)
trace.set_tracer_provider(provider)
${instrument}`;
}

/** Every Python framework takes the ids the same way: `hyperion.*` wins over what it records. */
const PYTHON_IDENTITY = `from contextvars import ContextVar

from opentelemetry.sdk.trace import Span, SpanProcessor

conversation_id: ContextVar[str | None] = ContextVar("conversation_id", default=None)
end_user_id: ContextVar[str | None] = ContextVar("end_user_id", default=None)


class Identity(SpanProcessor):
    def on_start(self, span: Span, parent_context: object = None) -> None:
        if session := conversation_id.get():
            span.set_attribute("hyperion.session.id", session)
        if user := end_user_id.get():
            span.set_attribute("hyperion.user.id", user)


provider.add_span_processor(Identity())

# In your request handler, before the agent runs:
conversation_id.set(request.conversation_id)
end_user_id.set(request.user_id)`;

function typescriptExporter(imports: string, after: string) {
  return (
    endpoint: string,
  ) => `${imports}import { OTLPTraceExporter } from "@opentelemetry/exporter-trace-otlp-http";
import { resourceFromAttributes } from "@opentelemetry/resources";
import { NodeSDK } from "@opentelemetry/sdk-node";

const sdk = new NodeSDK({
  resource: resourceFromAttributes({
    "service.name": "support-agent",
    // The agent's key in Hyperion, and the version this deploy runs.
    "hyperion.target.key": "support-bot",
    "hyperion.target.version": 1,
  }),
  traceExporter: new OTLPTraceExporter({
    url: "${endpoint}",
    headers: { Authorization: \`Bearer \${process.env.HYPERION_INGEST_KEY}\` },
  }),
});
sdk.start();${after}`;
}

export const FRAMEWORKS: Framework[] = [
  {
    id: "openai-python",
    name: "OpenAI Python",
    via: "opentelemetry-instrumentation-openai-v2",
    language: "python",
    install: `pip install openai ${OTEL_PY} opentelemetry-instrumentation-openai-v2`,
    env: "OTEL_INSTRUMENTATION_GENAI_CAPTURE_MESSAGE_CONTENT=SPAN_ONLY",
    exporter: pythonExporter(
      "from opentelemetry.instrumentation.openai_v2 import OpenAIInstrumentor",
      "OpenAIInstrumentor().instrument(tracer_provider=provider)",
    ),
    identity: PYTHON_IDENTITY,
    doc: "openai-python.md",
  },
  {
    id: "openai-agents",
    name: "OpenAI Agents SDK",
    via: "openinference-instrumentation-openai-agents",
    language: "python",
    install: `pip install openai-agents ${OTEL_PY} openinference-instrumentation-openai-agents`,
    env: null,
    exporter: pythonExporter(
      "from openinference.instrumentation.openai_agents import OpenAIAgentsInstrumentor",
      "OpenAIAgentsInstrumentor().instrument(tracer_provider=provider)",
    ),
    identity: PYTHON_IDENTITY,
    doc: "openai-agents-sdk.md",
  },
  {
    id: "langchain",
    name: "LangChain and LangGraph",
    via: "openinference-instrumentation-langchain",
    language: "python",
    install: `pip install langchain langchain-openai langgraph ${OTEL_PY} openinference-instrumentation-langchain`,
    env: null,
    exporter: pythonExporter(
      "from openinference.instrumentation.langchain import LangChainInstrumentor",
      "LangChainInstrumentor().instrument(tracer_provider=provider)",
    ),
    identity: PYTHON_IDENTITY,
    doc: "langchain-langgraph.md",
  },
  {
    id: "llamaindex",
    name: "LlamaIndex",
    via: "openinference-instrumentation-llama-index",
    language: "python",
    install: `pip install llama-index llama-index-llms-openai ${OTEL_PY} openinference-instrumentation-llama-index`,
    env: null,
    exporter: pythonExporter(
      "from openinference.instrumentation.llama_index import LlamaIndexInstrumentor",
      "LlamaIndexInstrumentor().instrument(tracer_provider=provider)",
    ),
    identity: PYTHON_IDENTITY,
    doc: "llamaindex.md",
  },
  {
    id: "crewai",
    name: "CrewAI",
    via: "openinference-instrumentation-crewai",
    language: "python",
    install: `pip install crewai ${OTEL_PY} openinference-instrumentation-crewai`,
    env: null,
    exporter: pythonExporter(
      "from openinference.instrumentation.crewai import CrewAIInstrumentor",
      "# The event listener adds the model-call spans; without it only crews and tools are recorded.\nCrewAIInstrumentor().instrument(tracer_provider=provider, use_event_listener=True)",
    ),
    identity: PYTHON_IDENTITY,
    doc: "crewai.md",
  },
  {
    id: "pydantic-ai",
    name: "Pydantic AI",
    via: "built in, Agent.instrument_all()",
    language: "python",
    install: `pip install pydantic-ai ${OTEL_PY}`,
    env: null,
    exporter: pythonExporter("from pydantic_ai import Agent", "Agent.instrument_all()"),
    identity: PYTHON_IDENTITY,
    doc: "pydantic-ai.md",
  },
  {
    id: "vercel-ai-7",
    name: "Vercel AI SDK 7",
    via: "@ai-sdk/otel",
    language: "typescript",
    install:
      "npm install ai @ai-sdk/openai @ai-sdk/otel @opentelemetry/sdk-node @opentelemetry/exporter-trace-otlp-http @opentelemetry/resources",
    env: null,
    exporter: typescriptExporter(
      'import { OpenTelemetry } from "@ai-sdk/otel";\nimport { registerTelemetry } from "ai";\n',
      '\nregisterTelemetry(new OpenTelemetry());\n\n// On each call:\n// generateText({ ..., telemetry: { isEnabled: true, functionId: "support-agent" } })',
    ),
    identity: `import { trace } from "@opentelemetry/api";

const tracer = trace.getTracer("support-agent");

// In your request handler: one span per turn, carrying the ids.
await tracer.startActiveSpan("support-turn", async (span) => {
  span.setAttribute("hyperion.session.id", conversationId);
  span.setAttribute("hyperion.user.id", userId);
  try {
    return await generateText({ /* … */ telemetry: { isEnabled: true } });
  } finally {
    span.end();
  }
});`,
    doc: "vercel-ai-sdk-7.md",
  },
  {
    id: "vercel-ai-5",
    name: "Vercel AI SDK 5",
    via: "built in, experimental_telemetry",
    language: "typescript",
    install:
      "npm install ai @ai-sdk/openai @opentelemetry/sdk-node @opentelemetry/exporter-trace-otlp-http @opentelemetry/resources",
    env: null,
    exporter: typescriptExporter(
      "",
      '\n\n// On each call:\n// generateText({ ..., experimental_telemetry: { isEnabled: true, functionId: "support-agent" } })',
    ),
    identity: `const result = await generateText({
  // …
  experimental_telemetry: {
    isEnabled: true,
    functionId: "support-agent",
    metadata: { sessionId: conversationId, userId },
  },
});`,
    doc: "vercel-ai-sdk.md",
  },
];

export const DOCS_BASE = "https://github.com/RantAI-dev/Hyperion/blob/main/docs/integrations/";

/** The OTLP/HTTP traces endpoint of the server this page was loaded from. */
export function endpointOf(origin: string): string {
  return `${origin.replace(/\/+$/, "")}/otlp/v1/traces`;
}

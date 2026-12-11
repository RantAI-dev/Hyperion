# Framework integrations

Any agent that exports OpenTelemetry traces over OTLP/HTTP to Hyperion works, but these seven have
a recorded export and a test that proves what Hyperion reads. Each page is a working program in
`examples/integrations/`, not a sketch.

Every page assumes a project API key with the ingest scope (`hyp_sk_…`) and a base URL such as
`https://hyperion.example.com`. The endpoint is `<base>/otlp/v1/traces`. The exporter sends
`Authorization: Bearer <key>`; nothing else is needed.

| Framework | Instrumentation | Page |
|---|---|---|
| OpenAI Python client | `opentelemetry-instrumentation-openai-v2` (GenAI) | [openai-python.md](openai-python.md) |
| OpenAI Agents SDK | `openinference-instrumentation-openai-agents` | [openai-agents-sdk.md](openai-agents-sdk.md) |
| LangChain + LangGraph | `openinference-instrumentation-langchain` | [langchain-langgraph.md](langchain-langgraph.md) |
| LlamaIndex | `openinference-instrumentation-llama-index` | [llamaindex.md](llamaindex.md) |
| CrewAI | `openinference-instrumentation-crewai` | [crewai.md](crewai.md) |
| Pydantic AI | built into `pydantic-ai`, `Agent.instrument_all()` | [pydantic-ai.md](pydantic-ai.md) |
| Vercel AI SDK 5 (TypeScript) | built into `ai`, `experimental_telemetry` (`ai.*`) | [vercel-ai-sdk.md](vercel-ai-sdk.md) |
| Vercel AI SDK 7 (TypeScript) | `@ai-sdk/otel` (GenAI) | [vercel-ai-sdk-7.md](vercel-ai-sdk-7.md) |

## What Hyperion reads

Names are checked in this order; the first present wins.

| Field | Attribute names |
|---|---|
| Input text | `hyperion.input`, `gen_ai.input.messages`, OpenInference `llm.input_messages.*`, `gen_ai.prompt.*`, `input.value`, `ai.prompt.messages` |
| Output text | `hyperion.output`, `gen_ai.output.messages`, OpenInference `llm.output_messages.*`, `gen_ai.completion.*`, `output.value`, `ai.response.text` |
| Model | `gen_ai.response.model`, `gen_ai.request.model`, `llm.model_name`, `ai.model.id` |
| Provider | `gen_ai.provider.name`, `gen_ai.system`, `llm.provider`, `llm.system`, `ai.model.provider` |
| Tokens | `gen_ai.usage.input_tokens`/`output_tokens`, `gen_ai.usage.prompt_tokens`/`completion_tokens`, `llm.token_count.prompt`/`completion`, `ai.usage.promptTokens`/`completionTokens`, `ai.usage.inputTokens`/`outputTokens` |
| Session | `hyperion.session.id`, `gen_ai.conversation.id`, `session.id`, `ai.telemetry.metadata.sessionId`, `langfuse.session.id` |
| End user | `hyperion.user.id`, `enduser.id`, `user.id`, `ai.telemetry.metadata.userId`, `langfuse.user.id` |

`hyperion.*` always wins, which is how a program overrides what an instrumentor guessed. A tool
span (`gen_ai.operation.name = execute_tool`, an OpenInference `TOOL` span, or an `ai.toolCall`
span) is named for its tool, and its arguments and result become its input and output.

## Start with the instrumentor alone

Install the instrumentor, point the exporter at Hyperion, and run. No application span is needed:
when no root span carries readable text, the trace input is the latest user message of the earliest
model-call or agent span, and the trace output is the final assistant text of the latest-ending one.
A root span that does arrive later replaces a derived value, and a derived value never overwrites an
explicit `hyperion.input`/`hyperion.output` or root text. A serialized framework document is parsed
for its message text and is never shown raw.

If you want the trace named for your turn, or want a stable root above several calls, add your own
span: the last section of each page shows the optional version. It is not required for the fields
above.

## Recording a new one

`examples/integrations/capture/capture.py` writes the exact OTLP body a program sends. Add the
result as `rust/crates/hyperion-ingest/tests/fixtures/<framework>.json|.pb` and a test in
`rust/crates/hyperion-ingest/tests/framework_integrations.rs`, so an instrumentor upgrade that
drops an attribute fails the gate instead of a user's first day.

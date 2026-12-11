# Integrations examples

One runnable program per framework, each with pinned dependencies and a README. They answer the
same question against [`mock-openai`](mock-openai/), so every trace has the same tool call,
session and user. The guide for each is in [`docs/integrations/`](../../docs/integrations/).

| Directory | Framework |
|---|---|
| `openai-python/` | OpenAI Python client + `opentelemetry-instrumentation-openai-v2` |
| `openai-agents-sdk/` | OpenAI Agents SDK + OpenInference |
| `langchain-langgraph/` | LangChain + LangGraph + OpenInference |
| `llamaindex/` | LlamaIndex + OpenInference |
| `crewai/` | CrewAI + OpenInference |
| `pydantic-ai/` | Pydantic AI built-in telemetry |
| `vercel-ai-sdk/` | Vercel AI SDK 5 + `experimental_telemetry` (`ai.*`) |
| `vercel-ai-sdk-7/` | Vercel AI SDK 7 + `@ai-sdk/otel` (GenAI) |

[`capture/`](capture/) is the recording tool that wrote the fixtures in
`rust/crates/hyperion-ingest/tests/fixtures/`; it is not part of `scripts/check.sh`.

/**
 * Trace the Vercel AI SDK with its built-in OpenTelemetry telemetry.
 *
 *   npm ci
 *   python3 ../../mock-openai/server.py &
 *   OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces npm start
 *
 * `experimental_telemetry` records the `ai.*` attributes: operation, model and provider, prompt
 * messages, response text, token counts and each tool call. In AI SDK 5 it writes to the global
 * OpenTelemetry tracer provider configured below; AI SDK 7 moved this to `@ai-sdk/otel` and the
 * GenAI conventions, so pin 5 for these attribute names.
 */

import { createOpenAI } from "@ai-sdk/openai";
import { trace } from "@opentelemetry/api";
import { OTLPTraceExporter } from "@opentelemetry/exporter-trace-otlp-http";
import { resourceFromAttributes } from "@opentelemetry/resources";
import { NodeSDK } from "@opentelemetry/sdk-node";
import { generateText, jsonSchema, stepCountIs, tool } from "ai";

const QUESTION = "Where is order A-1001?";
const SESSION_ID = "demo-session-1";
const USER_ID = "demo-user-1";

const sdk = new NodeSDK({
  resource: resourceFromAttributes({
    "service.name": "hyperion-example-vercel-ai-sdk",
  }),
  traceExporter: new OTLPTraceExporter({
    url:
      process.env.OTEL_EXPORTER_OTLP_TRACES_ENDPOINT ??
      "http://127.0.0.1:4318/v1/traces",
    headers: {
      Authorization: `Bearer ${process.env.HYPERION_INGEST_KEY ?? ""}`,
    },
  }),
});
sdk.start();

const openai = createOpenAI({
  baseURL: process.env.OPENAI_BASE_URL ?? "http://127.0.0.1:4010/v1",
  apiKey: "sk-mock",
});

async function main(): Promise<void> {
  const tracer = trace.getTracer("hyperion.example.vercel");
  const answer = await tracer.startActiveSpan("support-turn", async (span) => {
    // The AI SDK has no session or end-user field, so this app span carries the ids.
    span.setAttribute("hyperion.session.id", SESSION_ID);
    span.setAttribute("hyperion.user.id", USER_ID);
    span.setAttribute("hyperion.input", QUESTION);
    const result = await generateText({
      model: openai("gpt-4o-mini"),
      prompt: QUESTION,
      tools: {
        get_order_status: tool({
          description: "Look up one order's status.",
          inputSchema: jsonSchema<{ orderId: string }>({
            type: "object",
            properties: { orderId: { type: "string" } },
            required: ["orderId"],
            additionalProperties: false,
          }),
          execute: async ({ orderId }) =>
            `Order ${orderId} has shipped and will arrive tomorrow.`,
        }),
      },
      stopWhen: stepCountIs(3),
      experimental_telemetry: { isEnabled: true, functionId: "support-agent" },
    });
    span.setAttribute("hyperion.output", result.text);
    span.end();
    return result.text;
  });
  console.log(answer);
}

main()
  .then(() => sdk.shutdown())
  .catch(async (error) => {
    console.error(error);
    await sdk.shutdown();
    process.exitCode = 1;
  });

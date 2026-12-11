/**
 * Trace the Vercel AI SDK 7 with `@ai-sdk/otel`.
 *
 *   npm ci
 *   python3 ../../mock-openai/server.py &
 *   OTEL_EXPORTER_OTLP_TRACES_ENDPOINT=http://127.0.0.1:4318/v1/traces npm start
 *
 * AI SDK 7 records the OpenTelemetry GenAI attributes (`gen_ai.*`) instead of the older `ai.*`
 * names. There is no trace metadata option, so the session and end-user ids are resource
 * attributes; Hyperion reads them as `hyperion.session.id` / `hyperion.user.id`.
 */

import { createOpenAI } from "@ai-sdk/openai";
import { OpenTelemetry } from "@ai-sdk/otel";
import { OTLPTraceExporter } from "@opentelemetry/exporter-trace-otlp-http";
import { resourceFromAttributes } from "@opentelemetry/resources";
import { NodeSDK } from "@opentelemetry/sdk-node";
import { generateText, jsonSchema, registerTelemetry, stepCountIs, tool } from "ai";

const QUESTION = "Where is order A-1001?";
const SESSION_ID = "demo-session-1";
const USER_ID = "demo-user-1";

const sdk = new NodeSDK({
  resource: resourceFromAttributes({
    "service.name": "hyperion-example-vercel-ai-sdk-7",
    "hyperion.session.id": SESSION_ID,
    "hyperion.user.id": USER_ID,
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
registerTelemetry(new OpenTelemetry());

const openai = createOpenAI({
  baseURL: process.env.OPENAI_BASE_URL ?? "http://127.0.0.1:4010/v1",
  apiKey: "sk-mock",
});

async function main(): Promise<void> {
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
    telemetry: { isEnabled: true, functionId: "support-agent" },
  });
  console.log(result.text);
}

main()
  .then(() => sdk.shutdown())
  .catch(async (error) => {
    console.error(error);
    await sdk.shutdown();
    process.exitCode = 1;
  });

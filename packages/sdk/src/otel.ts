/**
 * Span attributes Hyperion reads on top of the OpenTelemetry GenAI conventions. Set them on the
 * root span of each agent turn so traces join agent versions, conversations and users.
 */
export const HyperionAttributes = {
  /** The agent's key in Hyperion, e.g. "support-bot". */
  targetKey: "hyperion.target.key",
  /** The published version number (integer) that served this turn. */
  targetVersion: "hyperion.target.version",
  /** Conversation id: turns with the same id show as one conversation. */
  sessionId: "hyperion.session.id",
  /** Your end user's id (not an email); used for feedback and filtering. */
  userId: "hyperion.user.id",
  /** "production", "staging", … */
  environment: "hyperion.environment",
  /** String array, or a comma-separated string. */
  tags: "hyperion.tags",
  /** The prompt a call used, e.g. "support-reply"; set it on the span that sends the rendered prompt. */
  promptKey: "hyperion.prompt.key",
  /** The prompt version that was rendered, as an integer. */
  promptVersion: "hyperion.prompt.version",
  /** The user-visible input and output, when your instrumentation does not record them. */
  input: "hyperion.input",
  output: "hyperion.output",
  /** Cost of this span in micro-USD when you know it better than the price table. */
  costMicroUsd: "hyperion.cost_micro_usd",
} as const;

/**
 * Settings for an OTLP/HTTP trace exporter that sends to Hyperion, for example
 * `new OTLPTraceExporter(otlpExporterConfig({ baseUrl, apiKey }))`. The key needs the `ingest` scope.
 */
export function otlpExporterConfig(options: { baseUrl: string; apiKey: string }): {
  url: string;
  headers: Record<string, string>;
} {
  return {
    url: `${options.baseUrl.replace(/\/+$/, "")}/otlp/v1/traces`,
    headers: { Authorization: `Bearer ${options.apiKey}` },
  };
}

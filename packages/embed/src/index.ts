import { HyperionAgentQuality } from "./agent-quality";
import { HyperionFeedback } from "./feedback";
import { HyperionRunDiff } from "./run-diff";
import { HyperionTrace } from "./trace-view";

export { EmbedApiError, HyperionClient, type TokenProvider } from "./client";
export { HyperionAgentQuality, HyperionFeedback, HyperionRunDiff, HyperionTrace };

const elements: [string, CustomElementConstructor][] = [
  ["hyperion-agent-quality", HyperionAgentQuality],
  ["hyperion-run-diff", HyperionRunDiff],
  ["hyperion-trace", HyperionTrace],
  ["hyperion-feedback", HyperionFeedback],
];

// A host may load the script twice (two widgets, two bundles); defining a name twice throws.
for (const [name, element] of elements) {
  if (!customElements.get(name)) customElements.define(name, element);
}

declare global {
  interface HTMLElementTagNameMap {
    "hyperion-agent-quality": HyperionAgentQuality;
    "hyperion-run-diff": HyperionRunDiff;
    "hyperion-trace": HyperionTrace;
    "hyperion-feedback": HyperionFeedback;
  }
}

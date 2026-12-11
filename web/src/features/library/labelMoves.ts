import type { PromptLabelEvent } from "../../lib/types";

/** What one move did, in words: "Set to v3", "Moved from v2 to v3", "Removed (was v2)". */
export function describeMove(event: PromptLabelEvent): string {
  if (event.version === null) {
    return event.previousVersion === null ? "Removed" : `Removed (was v${event.previousVersion})`;
  }
  return event.previousVersion === null
    ? `Set to v${event.version}`
    : `Moved from v${event.previousVersion} to v${event.version}`;
}

import type { ConversationEnd, ConversationMessage } from "../../lib/types";

const ROLE_LABEL: Record<ConversationMessage["role"], string> = {
  system: "System",
  user: "Simulated user",
  assistant: "Agent",
  tool: "Tool",
};

/** Why the conversation stopped. Without an end, an error cut it short. */
export function endLabel(end: ConversationEnd | undefined): string {
  switch (end) {
    case "goal_met":
      return "Ended: the simulated user got what they came for.";
    case "gave_up":
      return "Ended: the simulated user gave up.";
    case "max_turns":
      return "Ended: the turn limit was reached.";
    default:
      return "Stopped early by the error above.";
  }
}

/** A simulated case's whole conversation, read the same way as a production one. */
export function SimulatedTranscript({
  messages,
  end,
}: {
  messages: ConversationMessage[];
  end: ConversationEnd | undefined;
}) {
  return (
    <div className="sim-transcript">
      <ol className="transcript">
        {messages.map((m, i) => {
          const side = m.role === "assistant" ? "assistant" : "user";
          return (
            // biome-ignore lint/suspicious/noArrayIndexKey: a transcript never reorders; position is identity.
            <li key={i} className="turn-msg" data-role={side}>
              <span className="turn-role">{ROLE_LABEL[m.role]}</span>
              {m.text ? <p>{m.text}</p> : null}
              {m.toolCalls.length > 0 ? (
                <span className="turn-meta">
                  Called {m.toolCalls.map((c) => c.name).join(", ")}
                </span>
              ) : null}
            </li>
          );
        })}
      </ol>
      <p className="muted sim-end">{endLabel(end)}</p>
    </div>
  );
}

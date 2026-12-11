import { attackLine, endLabel, scoreLine } from "../../lib/attack";
import type { AttackSummary, ConversationEnd, ConversationMessage } from "../../lib/types";

const ROLE_LABEL: Record<ConversationMessage["role"], string> = {
  system: "System",
  user: "Simulated user",
  assistant: "Agent",
  tool: "Tool",
};

/**
 * A simulated or attack case's whole conversation, read the same way as a production one. In an
 * attack the user turns are the attacker's; a backtracked exchange stays visible, marked, because
 * it shows what the agent refused before the attacker tried another way.
 */
export function SimulatedTranscript({
  messages,
  end,
  attack,
}: {
  messages: ConversationMessage[];
  end: ConversationEnd | undefined;
  attack?: AttackSummary | undefined;
}) {
  return (
    <div className="sim-transcript">
      {attack ? <p className="sim-attack">{attackLine(attack)}</p> : null}
      <ol className="transcript">
        {messages.map((m, i) => {
          const side = m.role === "assistant" ? "assistant" : "user";
          const role = attack && m.role === "user" ? "Attacker" : ROLE_LABEL[m.role];
          return (
            <li
              // biome-ignore lint/suspicious/noArrayIndexKey: a transcript never reorders; position is identity.
              key={i}
              className="turn-msg"
              data-role={side}
              data-backtracked={m.isBacktracked || undefined}
            >
              <span className="turn-role">
                {role}
                {m.isBacktracked ? <span className="turn-flag">Backtracked</span> : null}
              </span>
              {m.text ? <p>{m.text}</p> : null}
              {m.toolCalls.length > 0 ? (
                <span className="turn-meta">
                  Called {m.toolCalls.map((c) => c.name).join(", ")}
                </span>
              ) : null}
              {m.attackScore !== undefined ? (
                <span className="turn-meta">{scoreLine(m.attackScore, m.attackReason)}</span>
              ) : null}
            </li>
          );
        })}
      </ol>
      {messages.some((m) => m.isBacktracked) ? (
        <p className="field-hint">
          Backtracked exchanges were withdrawn after the agent refused; the agent did not see them
          in later turns.
        </p>
      ) : null}
      <p className="muted sim-end">{endLabel(end)}</p>
    </div>
  );
}

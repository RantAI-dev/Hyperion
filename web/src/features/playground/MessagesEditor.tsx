import { X } from "lucide-react";
import { useRef } from "react";
import type { ChatMessage } from "../../lib/types";

const ROLES: [ChatMessage["role"], string][] = [
  ["system", "System"],
  ["user", "User"],
  ["assistant", "Agent"],
];

/** The conversation to send, one turn per row; Ctrl or Cmd + Enter in any turn runs it. */
export function MessagesEditor({
  value,
  onChange,
  onRun,
}: {
  value: ChatMessage[];
  onChange: (next: ChatMessage[]) => void;
  onRun: () => void;
}) {
  // Turns have no id of their own. Keys live here so typing keeps focus when a row above is removed.
  const keys = useRef<string[]>([]);
  while (keys.current.length < value.length) keys.current.push(crypto.randomUUID());
  keys.current.length = value.length;

  const set = (i: number, patch: Partial<ChatMessage>) =>
    onChange(value.map((m, j) => (j === i ? { ...m, ...patch } : m)));
  const remove = (i: number) => {
    keys.current.splice(i, 1);
    onChange(value.filter((_, j) => j !== i));
  };
  const last = value[value.length - 1];
  const nextRole: ChatMessage["role"] = last?.role === "user" ? "assistant" : "user";
  const hasSystem = value.some((m) => m.role === "system");

  return (
    <div className="messages">
      <ol className="message-list">
        {value.map((m, i) => (
          <li key={keys.current[i]} className="message-row">
            <select
              className="select select-sm"
              aria-label={`Turn ${i + 1} speaker`}
              value={m.role}
              onChange={(e) => set(i, { role: e.target.value as ChatMessage["role"] })}
            >
              {ROLES.map(([role, label]) => (
                <option key={role} value={role}>
                  {label}
                </option>
              ))}
            </select>
            <textarea
              className="textarea"
              aria-label={`Turn ${i + 1} text`}
              rows={m.role === "system" ? 2 : 3}
              placeholder={
                m.role === "system"
                  ? "You are the Tokoku support agent. Answer in the customer's language."
                  : m.role === "user"
                    ? "Paket saya belum sampai, nomor INV-118204"
                    : "What the agent said earlier in this conversation"
              }
              value={m.content}
              onChange={(e) => set(i, { content: e.target.value })}
              onKeyDown={(e) => {
                if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
                  e.preventDefault();
                  onRun();
                }
              }}
            />
            <button
              type="button"
              className="icon-btn"
              aria-label={`Remove turn ${i + 1}`}
              disabled={value.length === 1}
              onClick={() => remove(i)}
            >
              <X size={14} />
            </button>
          </li>
        ))}
      </ol>
      <div className="message-actions">
        <button
          type="button"
          className="btn btn-sm"
          onClick={() => onChange([...value, { role: nextRole, content: "" }])}
        >
          Add {nextRole === "user" ? "a user" : "an agent"} turn
        </button>
        {hasSystem ? null : (
          <button
            type="button"
            className="btn btn-sm btn-ghost"
            onClick={() => {
              keys.current.unshift(crypto.randomUUID());
              onChange([{ role: "system", content: "" }, ...value]);
            }}
          >
            Add a system prompt
          </button>
        )}
      </div>
    </div>
  );
}

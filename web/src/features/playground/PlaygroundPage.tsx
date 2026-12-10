import { useMutation, useQuery } from "@tanstack/react-query";
import { useNavigate, useSearch } from "@tanstack/react-router";
import { useState } from "react";
import { useTopbar } from "../../app/Shell";
import { Empty, ErrorCallout } from "../../components/Feedback";
import { Field } from "../../components/Field";
import { PageHead } from "../../components/Page";
import { api } from "../../lib/api";
import { ms, truncate } from "../../lib/format";
import { useProjectId } from "../../lib/hooks";
import type { ChatMessage, Target, TargetOutput } from "../../lib/types";
import { MessagesEditor } from "./MessagesEditor";
import { canRun, messagesToSend, type VarRow, varsOf } from "./request";
import { SaveCaseDialog } from "./SaveCaseDialog";
import { TargetAnswer } from "./TargetAnswer";

interface Exchange {
  id: string;
  targetId: string;
  messages: ChatMessage[];
  vars: Record<string, string>;
  output: TargetOutput;
  at: number;
}

/** How many earlier exchanges stay listed; they live only in this tab and are never stored. */
const KEEP = 8;

export function PlaygroundPage() {
  const projectId = useProjectId();
  const search = useSearch({ strict: false }) as { targetId?: string };
  const navigate = useNavigate();
  useTopbar([{ label: "Playground" }]);
  const [messages, setMessages] = useState<ChatMessage[]>([{ role: "user", content: "" }]);
  const [vars, setVars] = useState<VarRow[]>([]);
  const [history, setHistory] = useState<Exchange[]>([]);
  const [shown, setShown] = useState<string | null>(null);
  const [isSaving, setSaving] = useState(false);

  const targets = useQuery({
    queryKey: ["targets-all", projectId],
    queryFn: () => api.get<{ data: Target[] }>(`/v1/projects/${projectId}/targets`, { limit: 200 }),
  });
  const live = (targets.data?.data ?? []).filter((t) => !t.isArchived);
  const targetId = live.find((t) => t.id === search.targetId)?.id ?? live[0]?.id ?? "";
  const target = live.find((t) => t.id === targetId);
  const chooseTarget = (id: string) =>
    navigate({ to: ".", search: { targetId: id }, replace: true });

  const run = useMutation({
    mutationFn: () =>
      api.post<TargetOutput>(`/v1/projects/${projectId}/playground/run`, {
        targetId,
        messages: messagesToSend(messages),
        vars: varsOf(vars),
      }),
    onSuccess: (output) => {
      const exchange: Exchange = {
        id: crypto.randomUUID(),
        targetId,
        messages: messagesToSend(messages),
        vars: varsOf(vars),
        output,
        at: Date.now(),
      };
      setHistory((h) => [exchange, ...h].slice(0, KEEP));
      setShown(exchange.id);
    },
  });
  const ready = targetId !== "" && canRun(messages) && !run.isPending;
  const start = () => {
    if (ready) run.mutate();
  };
  const current = history.find((x) => x.id === shown) ?? null;
  const nameOf = (id: string) => live.find((t) => t.id === id)?.name ?? "A removed agent";

  return (
    <>
      <PageHead
        title="Playground"
        description="Send one request to an agent and read the whole answer: text, tool calls, retrieved context and cost. Nothing here is stored until you save it as a test case."
      />
      {targets.isError ? (
        <ErrorCallout error={targets.error} retry={() => targets.refetch()} />
      ) : targets.isSuccess && live.length === 0 ? (
        <Empty title="No agents yet">
          Add an agent first. The playground calls it with the same configuration and secrets a test
          run uses.
        </Empty>
      ) : (
        <div className="playground">
          <form
            className="playground-request form-grid"
            onSubmit={(e) => {
              e.preventDefault();
              start();
            }}
          >
            <Field
              label="Agent"
              hint={
                target?.latestVersion
                  ? `Current configuration, v${target.latestVersion.version}`
                  : undefined
              }
            >
              {(p) => (
                <select
                  {...p}
                  className="select"
                  value={targetId}
                  disabled={targets.isPending}
                  onChange={(e) => chooseTarget(e.target.value)}
                >
                  {targets.isPending ? <option value="">Loading agents…</option> : null}
                  {live.map((t) => (
                    <option key={t.id} value={t.id}>
                      {t.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
            <fieldset className="fieldset">
              <legend className="field-label">Conversation</legend>
              <MessagesEditor value={messages} onChange={setMessages} onRun={start} />
            </fieldset>
            <Variables rows={vars} onChange={setVars} />
            <div className="run-actions">
              <button
                type="submit"
                className="btn btn-primary"
                disabled={!ready}
                data-loading={run.isPending}
              >
                Send request
              </button>
              <span className="faint">or Ctrl + Enter in any turn</span>
            </div>
          </form>

          <div className="playground-answer">
            {run.isError ? <ErrorCallout error={run.error} /> : null}
            {run.isPending ? (
              <p className="answer-waiting" aria-live="polite">
                Waiting for {target?.name ?? "the agent"}. The call gives up after 25 seconds.
              </p>
            ) : current ? (
              <>
                <div className="answer-head">
                  <h2>{nameOf(current.targetId)}</h2>
                  <button type="button" className="btn btn-sm" onClick={() => setSaving(true)}>
                    Save as a test case
                  </button>
                </div>
                <TargetAnswer output={current.output} projectId={projectId} />
              </>
            ) : run.isError ? null : (
              <p className="faint answer-waiting">
                The answer appears here. Write a user turn and send it.
              </p>
            )}
            {history.length > 1 ? (
              <section className="earlier" aria-label="Earlier in this tab">
                <h3>Earlier in this tab</h3>
                <ol className="plain-list">
                  {history.map((x) => (
                    <li key={x.id}>
                      <button
                        type="button"
                        className="earlier-item"
                        aria-current={x.id === shown ? "true" : undefined}
                        onClick={() => {
                          setShown(x.id);
                          setMessages(x.messages);
                          setVars(Object.entries(x.vars).map(([name, value]) => ({ name, value })));
                          if (x.targetId !== targetId) chooseTarget(x.targetId);
                        }}
                      >
                        <span>
                          {truncate(
                            x.messages.filter((m) => m.role === "user").at(-1)?.content,
                            70,
                          )}
                        </span>
                        <span className="faint">
                          {nameOf(x.targetId)}, {ms(x.output.latencyMs)}
                        </span>
                      </button>
                    </li>
                  ))}
                </ol>
              </section>
            ) : null}
          </div>
        </div>
      )}
      {isSaving && current ? (
        <SaveCaseDialog
          projectId={projectId}
          targetId={current.targetId}
          messages={current.messages}
          vars={current.vars}
          answer={current.output.text}
          onClose={() => setSaving(false)}
        />
      ) : null}
    </>
  );
}

function Variables({ rows, onChange }: { rows: VarRow[]; onChange: (next: VarRow[]) => void }) {
  const set = (i: number, patch: Partial<VarRow>) =>
    onChange(rows.map((r, j) => (j === i ? { ...r, ...patch } : r)));
  return (
    <details className="disclosure" open={rows.length > 0}>
      <summary>Variables{rows.length > 0 ? ` (${rows.length})` : ""}</summary>
      <p className="field-hint">
        Filled into <code>{"{{ name }}"}</code> placeholders in the agent's request template.
      </p>
      <div className="var-rows">
        {rows.map((r, i) => (
          // Rows are only appended or edited in place, never reordered.
          // biome-ignore lint/suspicious/noArrayIndexKey: see above.
          <div key={i} className="var-row">
            <input
              className="input data"
              aria-label={`Variable ${i + 1} name`}
              placeholder="order_id"
              value={r.name}
              onChange={(e) => set(i, { name: e.target.value })}
            />
            <input
              className="input"
              aria-label={`Variable ${i + 1} value`}
              placeholder="INV-118204"
              value={r.value}
              onChange={(e) => set(i, { value: e.target.value })}
            />
          </div>
        ))}
      </div>
      <button
        type="button"
        className="btn btn-sm btn-ghost"
        onClick={() => onChange([...rows, { name: "", value: "" }])}
      >
        Add a variable
      </button>
    </details>
  );
}

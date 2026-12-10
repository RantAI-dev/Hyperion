import { useQuery } from "@tanstack/react-query";
import { Plus, Trash2 } from "lucide-react";
import { useState } from "react";
import { Field } from "../../components/Field";
import { api } from "../../lib/api";
import type { SecretName, Target, TargetKind } from "../../lib/types";

export interface TargetDraft {
  key: string;
  name: string;
  description: string;
  kind: Exclude<TargetKind, "callback">;
  url: string;
  headers: { id: string; name: string; value: string }[];
  body: string;
  textPointer: string;
  baseUrl: string;
  model: string;
  apiKeySecret: string;
  systemPrompt: string;
}

export function emptyDraft(): TargetDraft {
  return {
    key: "",
    name: "",
    description: "",
    kind: "http",
    url: "",
    headers: [],
    body: '{\n  "input": "{{ input }}"\n}',
    textPointer: "/output",
    baseUrl: "",
    model: "",
    apiKeySecret: "",
    systemPrompt: "",
  };
}

export function draftFromTarget(t: Target): TargetDraft {
  const c = t.config as Record<string, unknown>;
  const str = (v: unknown) => (typeof v === "string" ? v : "");
  const secretOf = (v: unknown) => str(v).match(/secrets\.([A-Z0-9_]+)/)?.[1] ?? "";
  const headers = Object.entries((c.headers as Record<string, string> | undefined) ?? {}).map(
    ([name, value]) => ({ id: crypto.randomUUID(), name, value }),
  );
  return {
    key: t.key,
    name: t.name,
    description: t.description,
    kind: t.kind === "callback" ? "http" : t.kind,
    url: str(c.url),
    headers,
    body: c.body ? JSON.stringify(c.body, null, 2) : emptyDraft().body,
    textPointer: str((c.response as Record<string, unknown> | undefined)?.text) || "/output",
    baseUrl: str(c.baseUrl),
    model: str(c.model),
    apiKeySecret: secretOf(c.apiKey),
    systemPrompt: str(c.systemPrompt),
  };
}

/** The adapter config the server stores. Secrets stay references; their values never leave the server. */
export function configFromDraft(d: TargetDraft): {
  config: Record<string, unknown>;
  bodyError?: string;
} {
  if (d.kind === "http") {
    let body: unknown;
    try {
      body = JSON.parse(d.body);
    } catch {
      return { config: {}, bodyError: "The request body is not valid JSON." };
    }
    return {
      config: {
        url: d.url,
        method: "POST",
        headers: Object.fromEntries(
          d.headers.filter((h) => h.name.trim()).map((h) => [h.name.trim(), h.value]),
        ),
        body,
        response: { text: d.textPointer },
      },
    };
  }
  const config: Record<string, unknown> = { model: d.model };
  if (d.baseUrl.trim()) config.baseUrl = d.baseUrl.trim();
  if (d.apiKeySecret) config.apiKey = `{{ secrets.${d.apiKeySecret} }}`;
  if (d.systemPrompt.trim()) config.systemPrompt = d.systemPrompt;
  return { config };
}

export function slugify(text: string): string {
  return text
    .toLowerCase()
    .normalize("NFKD")
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 64);
}

export function TargetFields({
  draft,
  onChange,
  projectId,
  isNew,
  errors,
}: {
  draft: TargetDraft;
  onChange: (d: TargetDraft) => void;
  projectId: string;
  isNew: boolean;
  errors: Record<string, string | undefined>;
}) {
  const [keyTouched, setKeyTouched] = useState(!isNew);
  const secrets = useQuery({
    queryKey: ["secrets", projectId],
    queryFn: () => api.get<{ data: SecretName[] }>(`/v1/projects/${projectId}/secrets`),
  });
  const set = <K extends keyof TargetDraft>(key: K, value: TargetDraft[K]) =>
    onChange({ ...draft, [key]: value });

  return (
    <div className="form-grid">
      <div className="form-row">
        <Field label="Name" error={errors.name}>
          {(p) => (
            <input
              {...p}
              className="input"
              value={draft.name}
              onChange={(e) =>
                onChange({
                  ...draft,
                  name: e.target.value,
                  key: keyTouched ? draft.key : slugify(e.target.value),
                })
              }
            />
          )}
        </Field>
        <Field
          label="Key"
          hint="Used in suites, the CLI and trace attributes. Cannot change later."
          error={errors.key}
        >
          {(p) => (
            <input
              {...p}
              className="input data"
              value={draft.key}
              disabled={!isNew}
              onChange={(e) => {
                setKeyTouched(true);
                set("key", e.target.value);
              }}
            />
          )}
        </Field>
      </div>
      <Field
        label="What it does"
        hint="One sentence. Red-team scans use it to probe off-topic requests."
      >
        {(p) => (
          <input
            {...p}
            className="input"
            value={draft.description}
            onChange={(e) => set("description", e.target.value)}
          />
        )}
      </Field>
      <fieldset className="choice">
        <legend className="field-label">How Hyperion reaches it</legend>
        {(
          [
            ["http", "Your HTTP endpoint", "Any service that takes a message and returns a reply."],
            [
              "openai",
              "OpenAI-compatible model",
              "OpenAI, Azure, vLLM, Ollama, LiteLLM and others.",
            ],
            ["anthropic", "Anthropic model", "Claude models through the Messages API."],
          ] as const
        ).map(([kind, title, text]) => (
          <label key={kind} className="choice-option" data-checked={draft.kind === kind}>
            <input
              type="radio"
              name="kind"
              value={kind}
              checked={draft.kind === kind}
              onChange={() => set("kind", kind)}
            />
            <span>
              <strong>{title}</strong>
              <span className="muted">{text}</span>
            </span>
          </label>
        ))}
      </fieldset>

      {draft.kind === "http" ? (
        <>
          <Field label="Endpoint URL" error={errors.url}>
            {(p) => (
              <input
                {...p}
                className="input data"
                placeholder="https://agents.example.com/chat"
                value={draft.url}
                onChange={(e) => set("url", e.target.value)}
              />
            )}
          </Field>
          <div className="field">
            <span className="field-label">Headers</span>
            {draft.headers.map((h) => (
              <div key={h.id} className="kv-row">
                <input
                  className="input data"
                  aria-label="Header name"
                  placeholder="Authorization"
                  value={h.name}
                  onChange={(e) =>
                    set(
                      "headers",
                      draft.headers.map((x) =>
                        x.id === h.id ? { ...x, name: e.target.value } : x,
                      ),
                    )
                  }
                />
                <input
                  className="input data"
                  aria-label="Header value"
                  placeholder="Bearer {{ secrets.AGENT_TOKEN }}"
                  value={h.value}
                  onChange={(e) =>
                    set(
                      "headers",
                      draft.headers.map((x) =>
                        x.id === h.id ? { ...x, value: e.target.value } : x,
                      ),
                    )
                  }
                />
                <button
                  type="button"
                  className="icon-btn"
                  aria-label="Remove header"
                  onClick={() =>
                    set(
                      "headers",
                      draft.headers.filter((x) => x.id !== h.id),
                    )
                  }
                >
                  <Trash2 size={15} />
                </button>
              </div>
            ))}
            <button
              type="button"
              className="btn btn-sm btn-ghost"
              style={{ justifySelf: "start" }}
              onClick={() =>
                set("headers", [...draft.headers, { id: crypto.randomUUID(), name: "", value: "" }])
              }
            >
              <Plus size={14} /> Add header
            </button>
            <span className="field-hint">
              Reference a project secret as <code>{"{{ secrets.NAME }}"}</code>; its value is never
              shown again.
            </span>
          </div>
          <Field
            label="Request body"
            hint={
              <>
                JSON template. <code>{"{{ input }}"}</code> is the user message,{" "}
                <code>{"{{ messages | tojson }}"}</code> the whole conversation,{" "}
                <code>{"{{ vars.name }}"}</code> a case variable.
              </>
            }
            error={errors.body}
          >
            {(p) => (
              <textarea
                {...p}
                className="textarea code"
                style={{ minHeight: "8rem" }}
                value={draft.body}
                onChange={(e) => set("body", e.target.value)}
              />
            )}
          </Field>
          <Field
            label="Where the reply is"
            hint="A JSON Pointer into the response, such as /output or /choices/0/message/content. Leave empty for a plain-text response."
          >
            {(p) => (
              <input
                {...p}
                className="input data"
                value={draft.textPointer}
                onChange={(e) => set("textPointer", e.target.value)}
              />
            )}
          </Field>
        </>
      ) : (
        <>
          <div className="form-row">
            <Field label="Model" error={errors.model}>
              {(p) => (
                <input
                  {...p}
                  className="input data"
                  placeholder={draft.kind === "openai" ? "gpt-4.1-mini" : "claude-sonnet-4"}
                  value={draft.model}
                  onChange={(e) => set("model", e.target.value)}
                />
              )}
            </Field>
            <Field label="API key" hint="A project secret. Add secrets in Settings.">
              {(p) => (
                <select
                  {...p}
                  className="select"
                  value={draft.apiKeySecret}
                  onChange={(e) => set("apiKeySecret", e.target.value)}
                >
                  <option value="">
                    {draft.kind === "openai"
                      ? "OPENAI_API_KEY (default)"
                      : "ANTHROPIC_API_KEY (default)"}
                  </option>
                  {(secrets.data?.data ?? []).map((s) => (
                    <option key={s.name} value={s.name}>
                      {s.name}
                    </option>
                  ))}
                </select>
              )}
            </Field>
          </div>
          <Field label="Base URL" hint="Leave empty for the provider's own API.">
            {(p) => (
              <input
                {...p}
                className="input data"
                placeholder={
                  draft.kind === "openai"
                    ? "https://api.openai.com/v1"
                    : "https://api.anthropic.com"
                }
                value={draft.baseUrl}
                onChange={(e) => set("baseUrl", e.target.value)}
              />
            )}
          </Field>
          <Field label="System prompt">
            {(p) => (
              <textarea
                {...p}
                className="textarea"
                value={draft.systemPrompt}
                onChange={(e) => set("systemPrompt", e.target.value)}
              />
            )}
          </Field>
        </>
      )}
    </div>
  );
}

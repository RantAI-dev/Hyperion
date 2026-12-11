/**
 * Prompt delivery: `client.prompts.get("support-reply")` fetches the version a label points at,
 * caches it, and renders it with the same `{{ name }}` variables the prompt editor records.
 *
 * The cache is per client instance. A fresh entry answers without a request; an expired one answers
 * at once and refreshes in the background with `If-None-Match`, and concurrent callers share that one
 * refresh. When the fetch fails, an entry that was served before is returned; with no entry the
 * caller's `fallback` is used, and with neither the `HyperionError` is thrown.
 */
import { type Http, HyperionError } from "./http";
import type { ChatMessage, PromptDetail } from "./types";

export type PromptTemplate = string | ChatMessage[];

/** What an app renders when the fetch fails and nothing is cached. */
export interface PromptFallback {
  template: PromptTemplate;
  config?: Record<string, unknown>;
}

export interface PromptOptions {
  /** Which label to follow. Default `"production"`. */
  label?: string;
  /** One exact version; when set, `label` is not sent. */
  version?: number;
  /** How long a fetched prompt stays fresh. Default 60_000. */
  cacheTtlMs?: number;
  /** Returned with `isFallback: true` when the fetch fails and nothing is cached. */
  fallback?: PromptFallback;
}

/**
 * A prompt version ready to use. `version` is `null` and `isFallback` is `true` when it is the
 * caller's fallback rather than a fetched version.
 */
export interface Prompt {
  key: string;
  version: number | null;
  template: PromptTemplate;
  config: Record<string, unknown>;
  variables: string[];
  isFallback: boolean;
  /** Renders the template with the given variables; keeps a chat template's roles. */
  render(vars?: Record<string, unknown>): string | ChatMessage[];
}

/** A template that names a variable the caller did not pass, or that reaches outside the object. */
export class PromptRenderError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "PromptRenderError";
  }
}

const DEFAULT_TTL_MS = 60_000;

interface CachedPrompt {
  version: number;
  template: PromptTemplate;
  config: Record<string, unknown>;
  variables: string[];
  etag: string | null;
  freshUntil: number;
}

/** One prompt fetch and its cache. Created by `Hyperion`, one per instance. */
export class Prompts {
  private readonly cache = new Map<string, CachedPrompt>();
  private readonly refreshing = new Map<string, Promise<void>>();

  constructor(
    private readonly http: Http,
    private readonly projectPath: (path: string) => string,
    private readonly now: () => number,
    private readonly projectKey: () => string,
  ) {}

  async get(key: string, options: PromptOptions = {}): Promise<Prompt> {
    const label = options.label ?? "production";
    const version = options.version;
    const ttl = options.cacheTtlMs ?? DEFAULT_TTL_MS;
    const cacheKey = this.cacheKey(key, version, label);
    const entry = this.cache.get(cacheKey);
    if (entry && this.now() < entry.freshUntil) return promptFrom(key, entry, false);
    if (entry) {
      this.refresh(cacheKey, key, version, label, ttl, entry);
      return promptFrom(key, entry, false);
    }
    try {
      const loaded = await this.load(key, version, label, null, ttl);
      if (!loaded) {
        throw new HyperionError(
          304,
          "invalid_request",
          "The server answered 304 to an unconditional request.",
        );
      }
      this.cache.set(cacheKey, loaded);
      return promptFrom(key, loaded, false);
    } catch (error) {
      if (options.fallback) return fallbackPrompt(key, options.fallback);
      throw error;
    }
  }

  /** Waits for every background refresh, for a shutdown hook or a test. */
  async settled(): Promise<void> {
    while (this.refreshing.size > 0) {
      await Promise.all([...this.refreshing.values()]);
    }
  }

  /** The resolved version of one label or version; `null` means the server answered 304. */
  private async load(
    key: string,
    version: number | undefined,
    label: string,
    etag: string | null,
    ttl: number,
  ): Promise<CachedPrompt | null> {
    const query = version === undefined ? { label } : { version };
    const headers = etag === null ? undefined : { "If-None-Match": etag };
    const result = await this.http.send<PromptDetail>(
      "GET",
      this.projectPath(`/prompts/${encodeURIComponent(key)}`),
      headers ? { query, headers } : { query },
    );
    if (result.status === 304) return null;
    const detail = result.body;
    const resolved = detail?.versions[0];
    if (!detail || !resolved) {
      throw new HyperionError(404, "not_found", `The prompt "${key}" has no version.`);
    }
    const config: Record<string, unknown> = { ...resolved.params };
    if (resolved.model !== null) config.model = resolved.model;
    return {
      version: resolved.version,
      template: resolved.template,
      config,
      variables: resolved.variables,
      etag: result.etag,
      freshUntil: this.now() + ttl,
    };
  }

  private refresh(
    cacheKey: string,
    key: string,
    version: number | undefined,
    label: string,
    ttl: number,
    entry: CachedPrompt,
  ): void {
    if (this.refreshing.has(cacheKey)) return;
    const task = (async () => {
      try {
        const loaded = await this.load(key, version, label, entry.etag, ttl);
        if (loaded) this.cache.set(cacheKey, loaded);
        else entry.freshUntil = this.now() + ttl;
      } catch {
        // Keep the stale entry: a prompt that was served before should survive an outage.
      }
    })().finally(() => {
      this.refreshing.delete(cacheKey);
    });
    this.refreshing.set(cacheKey, task);
  }

  private cacheKey(key: string, version: number | undefined, label: string): string {
    return JSON.stringify([
      this.projectKey(),
      key,
      version ?? null,
      version === undefined ? label : null,
    ]);
  }
}

function promptFrom(key: string, entry: CachedPrompt, isFallback: boolean): Prompt {
  return {
    key,
    version: entry.version,
    template: entry.template,
    config: entry.config,
    variables: entry.variables,
    isFallback,
    render: (vars = {}) => renderTemplate(entry.template, vars),
  };
}

function fallbackPrompt(key: string, fallback: PromptFallback): Prompt {
  return {
    key,
    version: null,
    template: fallback.template,
    config: fallback.config ?? {},
    variables: scanVariables(fallback.template),
    isFallback: true,
    render: (vars = {}) => renderTemplate(fallback.template, vars),
  };
}

/**
 * Renders a text template to a string and a chat template to messages, keeping each role.
 * Variable syntax is `{{ name }}` or `{{ a.b }}`, the subset the prompt editor scans. A variable
 * that is missing is an error that names it, as the server's own renderer does.
 */
export function renderTemplate(
  template: PromptTemplate,
  vars: Record<string, unknown>,
): string | ChatMessage[] {
  if (typeof template === "string") return renderText(template, vars);
  return template.map((message) => ({
    ...message,
    content: renderText(message.content, vars),
  }));
}

const VARIABLE = /\{\{\s*([A-Za-z0-9_]+(?:\.[A-Za-z0-9_]+)*)\s*\}\}/g;

function renderText(template: string, vars: Record<string, unknown>): string {
  return template.replace(VARIABLE, (_, expression: string) => {
    const value = lookup(vars, expression);
    if (value === undefined) {
      throw new PromptRenderError(`The prompt variable "${expression}" is not set.`);
    }
    return formatValue(value);
  });
}

/** Own properties only, so a template cannot reach a prototype such as `__proto__`. */
function lookup(vars: Record<string, unknown>, expression: string): unknown {
  let current: unknown = vars;
  for (const part of expression.split(".")) {
    if (typeof current !== "object" || current === null || !Object.hasOwn(current, part)) {
      return undefined;
    }
    current = (current as Record<string, unknown>)[part];
  }
  return current;
}

/** A null renders as nothing, a boolean JSON-style, and an object or list as JSON. */
function formatValue(value: unknown): string {
  if (value === null) return "";
  if (typeof value === "string") return value;
  if (typeof value === "number" || typeof value === "boolean") return String(value);
  return JSON.stringify(value);
}

/**
 * The `{{ name }}` variables a template interpolates, deduplicated and sorted, as the server scans
 * them. Used only for a fallback template, which never came from the server.
 */
export function scanVariables(template: PromptTemplate): string[] {
  const names = new Set<string>();
  for (const text of textsOf(template)) {
    for (const match of text.matchAll(VARIABLE)) {
      const expression = match[1] ?? "";
      if (!expression.includes(".")) names.add(expression);
    }
  }
  return [...names].sort();
}

function textsOf(template: PromptTemplate): string[] {
  return typeof template === "string" ? [template] : template.map((message) => message.content);
}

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
  /**
   * False when the template uses syntax `render` does not support (a filter, a `{% %}` block, a
   * comment, whitespace control, indexing or any other expression). `template` still holds it.
   */
  isRenderable: boolean;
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

/**
 * A template that uses Jinja syntax the SDK does not render. The message names the construct and
 * its position; render it on the server (the playground) or with a Jinja engine instead.
 */
export class PromptSyntaxError extends Error {
  constructor(
    readonly construct: string,
    readonly position: number,
    readonly messageIndex: number | null = null,
  ) {
    super(
      `Unsupported prompt template syntax "${construct}" at position ${position}` +
        (messageIndex === null ? "" : ` in message ${messageIndex}`) +
        ". Render it on the server (the playground) or with a Jinja engine.",
    );
    this.name = "PromptSyntaxError";
  }
}

const DEFAULT_TTL_MS = 60_000;

interface CachedPrompt {
  version: number;
  template: PromptTemplate;
  config: Record<string, unknown>;
  variables: string[];
  isRenderable: boolean;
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
      isRenderable: scanTemplate(resolved.template).problem === null,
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
    isRenderable: entry.isRenderable,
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
    isRenderable: scanTemplate(fallback.template).problem === null,
    render: (vars = {}) => renderTemplate(fallback.template, vars),
  };
}

/**
 * Renders a text template to a string and a chat template to messages, keeping each role.
 *
 * The supported syntax is exactly `{{ name }}` and `{{ a.b }}`, with optional inner whitespace.
 * Anything else (a `{% %}` block, a `|` filter, `{{-`/`-}}` whitespace control, indexing, a
 * `{# #}` comment or any other expression) throws `PromptSyntaxError` instead of returning the
 * text unchanged; check `isRenderable` before relying on `render`. A variable that is missing is a
 * `PromptRenderError` that names it, as the server's own renderer does.
 */
export function renderTemplate(
  template: PromptTemplate,
  vars: Record<string, unknown>,
): string | ChatMessage[] {
  const { problem } = scanTemplate(template);
  if (problem) {
    throw new PromptSyntaxError(problem.construct, problem.position, problem.messageIndex);
  }
  if (typeof template === "string") return renderText(template, vars);
  return template.map((message) => ({
    ...message,
    content: renderText(message.content, vars),
  }));
}

const SIMPLE_EXPRESSION = /^[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)*$/;

interface TemplateProblem {
  construct: string;
  position: number;
  messageIndex: number | null;
}

interface TemplateScan {
  variables: string[];
  problem: TemplateProblem | null;
}

function scanTemplate(template: PromptTemplate): TemplateScan {
  const variables = new Set<string>();
  const texts = typeof template === "string" ? [template] : template.map((m) => m.content);
  for (const [index, text] of texts.entries()) {
    const problem = scanText(text, typeof template === "string" ? null : index, variables);
    if (problem) return { variables: [...variables], problem };
  }
  return { variables: [...variables], problem: null };
}

/** The first construct the SDK cannot render, in the order it appears. */
function scanText(
  text: string,
  messageIndex: number | null,
  variables: Set<string>,
): TemplateProblem | null {
  const problem = (construct: string, position: number) => ({
    construct,
    position,
    messageIndex,
  });
  let cursor = 0;
  while (cursor < text.length) {
    const brace = text.indexOf("{", cursor);
    if (brace === -1) return null;
    const opener = text.slice(brace, brace + 2);
    if (opener === "{%") return problem("{% block", brace);
    if (opener === "{#") return problem("{# comment", brace);
    if (opener !== "{{") {
      cursor = brace + 1;
      continue;
    }
    if (text.startsWith("{{-", brace)) return problem("{{- whitespace control", brace);
    const close = text.indexOf("}}", brace + 2);
    if (close === -1) return problem("unclosed {{", brace);
    const raw = text.slice(brace + 2, close);
    if (raw.endsWith("-")) return problem("-}} whitespace control", close - 1);
    const expression = raw.trim();
    if (expression.length === 0) return problem("empty expression", brace);
    if (!SIMPLE_EXPRESSION.test(expression)) {
      const pipe = raw.indexOf("|");
      if (pipe !== -1) return problem("| filter", brace + 2 + pipe);
      const bracket = raw.search(/[[\]]/);
      if (bracket !== -1) return problem("[…] indexing", brace + 2 + bracket);
      return problem("expression", brace);
    }
    variables.add(expression);
    cursor = close + 2;
  }
  return null;
}

function renderText(template: string, vars: Record<string, unknown>): string {
  return template.replace(
    /\{\{\s*([A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)*)\s*\}\}/g,
    (_, expression: string) => {
      const value = lookup(vars, expression);
      if (value === undefined) {
        throw new PromptRenderError(`The prompt variable "${expression}" is not set.`);
      }
      return formatValue(value);
    },
  );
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

/**
 * A value interpolated into text, as `template.rs` prints it: a null is nothing, a boolean is
 * `true`/`false`, a string is itself, and a number, list or object uses the container form below.
 */
function formatValue(value: unknown): string {
  if (value === null) return "";
  if (typeof value === "boolean") return value ? "true" : "false";
  if (typeof value === "string") return value;
  if (typeof value === "number") return formatNumber(value);
  return reprValue(value);
}

/**
 * Python-style `repr` for a list or object, which is how the server prints one: single quotes
 * unless the string holds a `'` and no `"`, sorted object keys, `True`/`False` and `''` for a
 * nested null.
 */
function reprValue(value: unknown): string {
  if (value === null || value === undefined) return "''";
  switch (typeof value) {
    case "boolean":
      return value ? "True" : "False";
    case "string":
      return reprString(value);
    case "number":
      return formatNumber(value);
    case "object": {
      if (Array.isArray(value)) return `[${value.map(reprValue).join(", ")}]`;
      const record = value as Record<string, unknown>;
      const entries = Object.keys(record)
        .sort()
        .map((key) => `${reprString(key)}: ${reprValue(record[key])}`);
      return `{${entries.join(", ")}}`;
    }
    default:
      return String(value);
  }
}

function reprString(value: string): string {
  const escaped = value
    .replace(/\\/g, "\\\\")
    .replace(/\n/g, "\\n")
    .replace(/\r/g, "\\r")
    .replace(/\t/g, "\\t");
  if (escaped.includes("'") && !escaped.includes('"')) return `"${escaped}"`;
  return `'${escaped.replace(/'/g, "\\'")}'`;
}

/**
 * A number as the server prints it. Rust's float display never uses exponent notation, so an
 * exponent from `String(value)` is expanded; a whole float would print `3.0` here, but JavaScript
 * cannot tell `3.0` from `3` once JSON has been parsed, so a whole number prints as an integer.
 */
function formatNumber(value: number): string {
  if (Number.isInteger(value)) return String(value);
  return expandExponent(String(value));
}

function expandExponent(raw: string): string {
  const match = /^(-?)(\d+)(?:\.(\d+))?[eE]([+-]?\d+)$/.exec(raw);
  if (!match) return raw;
  const [, sign = "", whole = "", fraction = "", exponentText = ""] = match;
  const exponent = Number(exponentText);
  const digits = whole + fraction;
  const point = whole.length + exponent;
  if (point <= 0) return `${sign}0.${"0".repeat(-point)}${digits}`;
  if (point >= digits.length) return `${sign}${digits}${"0".repeat(point - digits.length)}.0`;
  return `${sign}${digits.slice(0, point)}.${digits.slice(point)}`;
}

/**
 * The `{{ name }}` variables a template interpolates, deduplicated and sorted, as the server scans
 * them. Used only for a fallback template, which never came from the server.
 */
export function scanVariables(template: PromptTemplate): string[] {
  const pattern = /\{\{\s*([A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)*)\s*\}\}/g;
  const names = new Set<string>();
  for (const text of textsOf(template)) {
    for (const match of text.matchAll(pattern)) {
      const expression = match[1] ?? "";
      if (!expression.includes(".")) names.add(expression);
    }
  }
  return [...names].sort();
}

function textsOf(template: PromptTemplate): string[] {
  return typeof template === "string" ? [template] : template.map((message) => message.content);
}

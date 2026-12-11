/** A failed API call. `code` is a row of the server's error table; branch on it, not on `message`. */
export class HyperionError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    readonly requestId: string | null = null,
    readonly details: Record<string, unknown> | null = null,
  ) {
    super(message);
    this.name = "HyperionError";
  }
}

export interface HttpOptions {
  baseUrl: string;
  apiKey: string;
  fetch?: typeof fetch;
  /** Retries for 429, 502, 503 and 504 on requests that are safe to repeat. Default 3. */
  maxRetries?: number;
  /** Per-attempt timeout. Default 30 s. */
  timeoutMs?: number;
  userAgent?: string;
}

export interface RequestOptions {
  query?: Record<string, string | number | boolean | null | undefined>;
  body?: unknown;
  /** Raw text body (e.g. YAML), sent with `contentType`. */
  text?: string;
  contentType?: string;
  idempotencyKey?: string;
  /** Extra request headers, such as `If-None-Match`. */
  headers?: Record<string, string>;
  signal?: AbortSignal;
}

/** One response with the pieces a conditional request needs. */
export interface HttpResult<T> {
  status: number;
  /** The `ETag` of a `200` or a `304`. */
  etag: string | null;
  /** The parsed body; `undefined` for `204` and `304`. */
  body: T | undefined;
}

const RETRYABLE = new Set([429, 502, 503, 504]);
const MAX_BACKOFF_MS = 20_000;

/** Delay before retry `attempt` (0-based): the server's Retry-After when given, else jittered backoff. */
export function retryDelay(
  attempt: number,
  retryAfter: string | null,
  random = Math.random,
): number {
  if (retryAfter) {
    const seconds = Number(retryAfter);
    if (Number.isFinite(seconds) && seconds >= 0) return Math.min(seconds * 1000, MAX_BACKOFF_MS);
    const at = Date.parse(retryAfter);
    if (!Number.isNaN(at)) return Math.min(Math.max(at - Date.now(), 0), MAX_BACKOFF_MS);
  }
  const base = Math.min(250 * 2 ** attempt, MAX_BACKOFF_MS);
  return base / 2 + random() * (base / 2);
}

export class Http {
  private readonly baseUrl: string;
  private readonly fetcher: typeof fetch;

  constructor(private readonly options: HttpOptions) {
    if (!options.apiKey) throw new TypeError("Hyperion: apiKey is required.");
    this.baseUrl = options.baseUrl.replace(/\/+$/, "");
    this.fetcher = options.fetch ?? globalThis.fetch.bind(globalThis);
  }

  async request<T>(method: string, path: string, options: RequestOptions = {}): Promise<T> {
    const result = await this.send<T>(method, path, options);
    return result.body as T;
  }

  /**
   * The same request as [`request`], keeping the status and the `ETag`. A `304 Not Modified` is a
   * result, not an error, because a conditional read asked for it.
   */
  async send<T>(
    method: string,
    path: string,
    options: RequestOptions = {},
  ): Promise<HttpResult<T>> {
    const url = new URL(`${this.baseUrl}${path}`);
    for (const [key, value] of Object.entries(options.query ?? {})) {
      if (value !== null && value !== undefined) url.searchParams.set(key, String(value));
    }
    const headers = new Headers({
      Authorization: `Bearer ${this.options.apiKey}`,
      Accept: "application/json",
    });
    if (this.options.userAgent) headers.set("User-Agent", this.options.userAgent);
    for (const [name, value] of Object.entries(options.headers ?? {})) headers.set(name, value);
    let body: string | undefined;
    if (options.text !== undefined) {
      body = options.text;
      headers.set("Content-Type", options.contentType ?? "text/plain");
    } else if (options.body !== undefined) {
      body = JSON.stringify(options.body);
      headers.set("Content-Type", "application/json");
    }
    if (options.idempotencyKey) headers.set("Idempotency-Key", options.idempotencyKey);

    // Repeating a write is only safe when the server can recognise the repeat.
    const canRetry = method === "GET" || Boolean(options.idempotencyKey);
    const maxRetries = canRetry ? (this.options.maxRetries ?? 3) : 0;
    for (let attempt = 0; ; attempt++) {
      const timeout = AbortSignal.timeout(this.options.timeoutMs ?? 30_000);
      const signal = options.signal ? AbortSignal.any([options.signal, timeout]) : timeout;
      let response: Response;
      try {
        const init: RequestInit = { method, headers, signal };
        if (body !== undefined) init.body = body;
        response = await this.fetcher(url, init);
      } catch (error) {
        if (options.signal?.aborted || attempt >= maxRetries) {
          throw new HyperionError(
            0,
            timeout.aborted ? "timeout" : "unavailable",
            timeout.aborted ? "The request timed out." : "Could not reach the Hyperion server.",
            null,
            { cause: error instanceof Error ? error.message : String(error) },
          );
        }
        await sleep(retryDelay(attempt, null), options.signal);
        continue;
      }
      if (RETRYABLE.has(response.status) && attempt < maxRetries) {
        await response.body?.cancel();
        await sleep(retryDelay(attempt, response.headers.get("Retry-After")), options.signal);
        continue;
      }
      const etag = response.headers.get("ETag");
      if (response.status === 304) return { status: 304, etag, body: undefined };
      if (!response.ok) throw await toError(response);
      if (response.status === 204) return { status: 204, etag, body: undefined };
      const type = response.headers.get("Content-Type") ?? "";
      const parsed = type.includes("json") ? await response.json() : await response.text();
      return { status: response.status, etag, body: parsed as T };
    }
  }
}

async function toError(response: Response): Promise<HyperionError> {
  const requestId = response.headers.get("X-Request-Id");
  try {
    const body = (await response.json()) as {
      error?: {
        code?: string;
        message?: string;
        requestId?: string;
        details?: Record<string, unknown>;
      };
    };
    if (body.error?.code) {
      return new HyperionError(
        response.status,
        body.error.code,
        body.error.message ?? body.error.code,
        body.error.requestId ?? requestId,
        body.error.details ?? null,
      );
    }
  } catch {
    // Not the API's error shape (a proxy page, an empty 502): the status alone says what happened.
  }
  return new HyperionError(
    response.status,
    response.status >= 500 ? "unavailable" : "invalid_request",
    `Request failed with status ${response.status}.`,
    requestId,
  );
}

export function sleep(ms: number, signal?: AbortSignal): Promise<void> {
  return new Promise((resolve, reject) => {
    if (signal?.aborted) return reject(signal.reason);
    const timer = setTimeout(resolve, ms);
    signal?.addEventListener(
      "abort",
      () => {
        clearTimeout(timer);
        reject(signal.reason);
      },
      { once: true },
    );
  });
}

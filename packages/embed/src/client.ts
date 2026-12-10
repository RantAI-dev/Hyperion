import { type EmbedClaims, expiresSoon, readClaims } from "./claims";

/** Returns a fresh embed token. The host signs it on its server; the secret never reaches the page. */
export type TokenProvider = () => Promise<string>;

/** A failed request, with the server's error code when it sent one. */
export class EmbedApiError extends Error {
  constructor(
    readonly status: number,
    readonly code: string,
    message: string,
    readonly requestId: string | null = null,
  ) {
    super(message);
    this.name = "EmbedApiError";
  }
}

export interface ClientOptions {
  baseUrl: string;
  token: string;
  tokenProvider?: TokenProvider | null;
  /** Called with each token the provider returns, so the element can keep it. */
  onToken?: (token: string) => void;
  fetch?: typeof fetch;
}

/** Calls the Hyperion REST API as the embed token's project. */
export class HyperionClient {
  private token: string;
  private claims: EmbedClaims | null;
  private readonly baseUrl: string;
  private readonly fetcher: typeof fetch;

  constructor(private readonly options: ClientOptions) {
    this.baseUrl = options.baseUrl.replace(/\/+$/, "");
    this.token = options.token;
    this.claims = readClaims(options.token);
    this.fetcher = options.fetch ?? globalThis.fetch.bind(globalThis);
  }

  get project(): string | null {
    return this.claims?.project ?? null;
  }

  get target(): string | null {
    return this.claims?.target ?? null;
  }

  can(permission: string): boolean {
    return this.claims?.permissions.includes(permission) ?? false;
  }

  get<T>(path: string, signal?: AbortSignal): Promise<T> {
    return this.request<T>("GET", path, undefined, signal);
  }

  post<T>(path: string, body: unknown, signal?: AbortSignal): Promise<T> {
    return this.request<T>("POST", path, body, signal);
  }

  private async request<T>(
    method: string,
    path: string,
    body: unknown,
    signal: AbortSignal | undefined,
  ): Promise<T> {
    if (this.claims && expiresSoon(this.claims)) await this.refresh();
    let response = await this.send(method, path, body, signal);
    if (response.status === 401 && this.options.tokenProvider) {
      await this.refresh();
      response = await this.send(method, path, body, signal);
    }
    if (!response.ok) throw await toError(response);
    if (response.status === 204) return undefined as T;
    return (await response.json()) as T;
  }

  private send(method: string, path: string, body: unknown, signal: AbortSignal | undefined) {
    if (!this.project) {
      return Promise.reject(
        new EmbedApiError(401, "unauthenticated", "The embed token is missing or unreadable."),
      );
    }
    const headers = new Headers({
      Authorization: `Bearer ${this.token}`,
      Accept: "application/json",
    });
    if (body !== undefined) headers.set("Content-Type", "application/json");
    const init: RequestInit = { method, headers, credentials: "omit" };
    if (body !== undefined) init.body = JSON.stringify(body);
    if (signal) init.signal = signal;
    return this.fetcher(`${this.baseUrl}/v1/projects/${this.project}${path}`, init);
  }

  private async refresh(): Promise<void> {
    const provider = this.options.tokenProvider;
    if (!provider) return;
    const next = await provider();
    const claims = readClaims(next);
    if (!claims)
      throw new EmbedApiError(401, "unauthenticated", "The new embed token is unreadable.");
    this.token = next;
    this.claims = claims;
    this.options.onToken?.(next);
  }
}

async function toError(response: Response): Promise<EmbedApiError> {
  try {
    const body = (await response.json()) as {
      error?: { code?: string; message?: string; requestId?: string };
    };
    if (body.error?.code) {
      return new EmbedApiError(
        response.status,
        body.error.code,
        body.error.message ?? body.error.code,
        body.error.requestId ?? null,
      );
    }
  } catch {
    // Not a JSON error body (a proxy page, an empty 502); the status alone describes it.
  }
  return new EmbedApiError(response.status, "unavailable", `Request failed (${response.status}).`);
}

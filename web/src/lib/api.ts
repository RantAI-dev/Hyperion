// The one HTTP client. Every request goes through `request`, so errors always arrive as ApiError.
import { ERROR_CODES, type ErrorCode } from "./error-codes";
import type { ApiErrorBody } from "./types";

export class ApiError extends Error {
  readonly status: number;
  readonly code: string;
  readonly requestId: string;
  readonly fieldErrors: NonNullable<ApiErrorBody["errors"]>;
  readonly details: Record<string, unknown>;

  constructor(status: number, body: ApiErrorBody) {
    super(body.message);
    this.status = status;
    this.code = body.code;
    this.requestId = body.requestId;
    this.fieldErrors = body.errors ?? [];
    this.details = body.details ?? {};
  }

  is(code: ErrorCode): boolean {
    return this.code === code;
  }

  fieldError(field: string): string | undefined {
    return this.fieldErrors.find((e) => e.field === field || e.field === `/${field}`)?.message;
  }
}

type Query = Record<string, string | number | boolean | null | undefined>;

export function withQuery(path: string, query?: Query): string {
  if (!query) return path;
  const params = new URLSearchParams();
  for (const [key, value] of Object.entries(query)) {
    if (value !== undefined && value !== null && value !== "") params.set(key, String(value));
  }
  const text = params.toString();
  return text ? `${path}?${text}` : path;
}

async function request<T>(
  method: string,
  path: string,
  body?: unknown,
  init?: RequestInit,
): Promise<T> {
  // One Headers object, so a caller's header replaces ours instead of being joined to it.
  const headers = new Headers({ Accept: "application/json" });
  if (method !== "GET") headers.set("X-Requested-With", "hyperion");
  let payload: BodyInit | undefined;
  if (typeof body === "string") {
    payload = body;
    headers.set("Content-Type", "text/yaml");
  } else if (body !== undefined) {
    payload = JSON.stringify(body);
    headers.set("Content-Type", "application/json");
  }
  new Headers(init?.headers).forEach((value, name) => {
    headers.set(name, value);
  });
  let response: Response;
  try {
    const options: RequestInit = { method, headers, credentials: "same-origin" };
    if (payload !== undefined) options.body = payload;
    response = await fetch(path, options);
  } catch {
    throw new ApiError(0, {
      code: "unavailable",
      message: "Hyperion is not reachable. Check your connection and try again.",
      requestId: "",
    });
  }
  if (response.status === 204) return undefined as T;
  const type = response.headers.get("content-type") ?? "";
  if (!response.ok) {
    if (type.includes("application/json")) {
      const parsed = (await response.json()) as { error?: ApiErrorBody };
      if (parsed.error) throw new ApiError(response.status, parsed.error);
    }
    const code = (Object.keys(ERROR_CODES) as ErrorCode[]).find(
      (c) => ERROR_CODES[c].status === response.status,
    );
    throw new ApiError(response.status, {
      code: code ?? "internal",
      message: code ? ERROR_CODES[code].message : ERROR_CODES.internal.message,
      requestId: response.headers.get("x-request-id") ?? "",
    });
  }
  if (type.includes("application/json")) return (await response.json()) as T;
  return (await response.text()) as T;
}

export const api = {
  get: <T>(path: string, query?: Query) => request<T>("GET", withQuery(path, query)),
  post: <T>(path: string, body?: unknown, init?: RequestInit) =>
    request<T>("POST", path, body ?? {}, init),
  put: <T>(path: string, body?: unknown) => request<T>("PUT", path, body ?? {}),
  patch: <T>(path: string, body: unknown) => request<T>("PATCH", path, body),
  del: <T = void>(path: string) => request<T>("DELETE", path),
};

/** A fresh Idempotency-Key for a POST whose repeat would do harm. */
export function idempotencyKey(): RequestInit {
  return { headers: { "Idempotency-Key": crypto.randomUUID() } };
}

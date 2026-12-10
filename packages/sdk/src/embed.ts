export type EmbedView = "agent_quality" | "run_diff" | "trace" | "case_editor";
export type EmbedPermission = "read" | "write_cases" | "feedback";

export interface EmbedTokenInput {
  /** The embed key's secret, from Settings → Embedding. Keep it on your server. */
  secret: string;
  /** The embed key's id. */
  keyId: string;
  org: string;
  project: string;
  /** Limit the token to one agent; omit for every agent in the project. */
  target?: string | null;
  views: EmbedView[];
  permissions?: EmbedPermission[];
  /** Your user's id. Feedback sent through the token is recorded under it. */
  subject: string;
  /** Lifetime in seconds, 60–3600. Default 900. */
  ttlSeconds?: number;
  /** Signing time, for tests. */
  now?: Date;
}

/**
 * Signs an embed token (HS256 JWT) for `<hyperion-*>` components. Runs on your server: Node 18+,
 * Bun, Deno, Cloudflare Workers — anything with WebCrypto. The server rejects tokens that live
 * longer than an hour, so short lifetimes plus a token provider on the page are the norm.
 */
export async function signEmbedToken(input: EmbedTokenInput): Promise<string> {
  const ttl = input.ttlSeconds ?? 900;
  if (!Number.isInteger(ttl) || ttl < 60 || ttl > 3600) {
    throw new RangeError("Hyperion: ttlSeconds must be a whole number from 60 to 3600.");
  }
  if (!input.secret) throw new TypeError("Hyperion: the embed key secret is required.");
  if (input.views.length === 0) throw new TypeError("Hyperion: grant at least one view.");
  const iat = Math.floor((input.now ?? new Date()).getTime() / 1000);
  const header = { alg: "HS256", typ: "JWT", kid: input.keyId };
  const payload = {
    iss: input.keyId,
    sub: input.subject,
    org: input.org,
    project: input.project,
    target: input.target ?? null,
    views: input.views,
    permissions: input.permissions ?? ["read"],
    iat,
    exp: iat + ttl,
  };
  const signingInput = `${base64url(json(header))}.${base64url(json(payload))}`;
  const key = await crypto.subtle.importKey(
    "raw",
    new TextEncoder().encode(input.secret),
    { name: "HMAC", hash: "SHA-256" },
    false,
    ["sign"],
  );
  const signature = await crypto.subtle.sign("HMAC", key, new TextEncoder().encode(signingInput));
  return `${signingInput}.${base64url(new Uint8Array(signature))}`;
}

const json = (value: unknown) => new TextEncoder().encode(JSON.stringify(value));

function base64url(bytes: Uint8Array): string {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

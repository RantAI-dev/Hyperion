/** The parts of an embed token the components read. The server verifies the token; this does not. */
export interface EmbedClaims {
  project: string;
  target: string | null;
  views: string[];
  permissions: string[];
  exp: number | null;
}

/**
 * Reads the payload of an embed JWT, only to know which project and agent to ask for and which
 * controls to show. A forged token gains nothing here: every request is still checked by the server.
 */
export function readClaims(token: string): EmbedClaims | null {
  const payload = token.split(".")[1];
  if (!payload) return null;
  let parsed: unknown;
  try {
    const base64 = payload.replace(/-/g, "+").replace(/_/g, "/");
    const padded = base64.padEnd(base64.length + ((4 - (base64.length % 4)) % 4), "=");
    const bytes = Uint8Array.from(atob(padded), (c) => c.charCodeAt(0));
    parsed = JSON.parse(new TextDecoder().decode(bytes));
  } catch {
    return null;
  }
  if (typeof parsed !== "object" || parsed === null) return null;
  const claims = parsed as Record<string, unknown>;
  if (typeof claims.project !== "string" || claims.project === "") return null;
  return {
    project: claims.project,
    target: typeof claims.target === "string" ? claims.target : null,
    views: strings(claims.views),
    permissions: strings(claims.permissions),
    exp: typeof claims.exp === "number" ? claims.exp : null,
  };
}

function strings(value: unknown): string[] {
  return Array.isArray(value) ? value.filter((v): v is string => typeof v === "string") : [];
}

/** True when the token expires within `marginSeconds` (or already has). */
export function expiresSoon(claims: EmbedClaims, nowMs = Date.now(), marginSeconds = 30): boolean {
  return claims.exp !== null && claims.exp * 1000 - nowMs <= marginSeconds * 1000;
}

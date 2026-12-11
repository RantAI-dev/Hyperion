// Wire types of the REST API (docs/api.md). Field names match the server exactly.
import type { RunStatus } from "./runs";

export type Id = string;
export type Instant = string;

export interface Page<T> {
  data: T[];
  nextCursor: string | null;
}

export interface User {
  id: Id;
  email: string;
  name: string;
  isInstanceAdmin: boolean;
  createdAt: Instant;
}

export type Role = "owner" | "admin" | "member" | "viewer";

/** The role a person gets in an org when they sign in through its identity provider. */
export type SsoDefaultRole = "member" | "viewer";

/** One organisation's OpenID Connect connection. The client secret is never returned. */
export interface SsoConnection {
  issuer: string;
  clientId: string;
  defaultRole: SsoDefaultRole;
  /** Members of the org must sign in through the provider; owners keep password login. */
  isRequired: boolean;
  isEnabled: boolean;
  /** The callback to register at the provider; `null` without `HYPERION_PUBLIC_URL`. */
  redirectUri: string | null;
  /** The link to share with this org's people. */
  signInUrl: string;
  createdAt: Instant;
  updatedAt: Instant;
}

/** The body of `PUT /v1/orgs/{orgId}/sso`; `clientSecret` is required on create. */
export interface SsoConnectionInput {
  issuer: string;
  clientId: string;
  clientSecret?: string;
  defaultRole: SsoDefaultRole;
  isRequired: boolean;
  isEnabled: boolean;
}

/** What the sign-in page shows for an org slug. */
export interface AuthMethods {
  password: boolean;
  sso: boolean;
}

export interface Org {
  id: Id;
  slug: string;
  name: string;
  externalId: string | null;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface Me {
  user: User;
  orgs: { org: Org; role: Role }[];
}

export interface ProjectSettings {
  retentionDays: number | null;
  redaction: { kinds: string[] };
  budgetMicroUsdPerMonth: number | null;
}

export interface Project {
  id: Id;
  orgId: Id;
  slug: string;
  name: string;
  externalId: string | null;
  settings: Partial<ProjectSettings>;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface Member {
  userId: Id;
  email: string;
  name: string;
  role: Role;
  /** SCIM suspended this membership; it no longer grants access. */
  isSuspended: boolean;
  /** The role comes from the identity provider's mapped groups, so an admin cannot set it. */
  isRoleFromGroups: boolean;
  createdAt: Instant;
}

export type Scope = "ingest" | "read" | "write" | "admin";

export interface ApiKey {
  id: Id;
  orgId: Id;
  projectId: Id | null;
  name: string;
  prefix: string;
  scopes: Scope[];
  lastUsedAt: Instant | null;
  revokedAt: Instant | null;
  createdAt: Instant;
}

export interface EmbedKey {
  id: Id;
  orgId: Id;
  name: string;
  /** Sites allowed to show views signed with this key; empty means any site. */
  allowedOrigins: string[];
  revokedAt: Instant | null;
  createdAt: Instant;
}

export interface SecretName {
  name: string;
  createdAt: Instant;
  updatedAt: Instant;
}

/** One recorded change, newest first in `GET /v1/orgs/{orgId}/audit-events`. */
export interface AuditEvent {
  id: Id;
  orgId: Id;
  projectId: Id | null;
  actorType: "user" | "api_key" | "embed" | "system" | (string & {});
  actorId: string | null;
  /** `<resource>.<verb>`, such as `api_key.created`. */
  action: string;
  resourceType: string;
  resourceId: string | null;
  /** Names and keys of what changed; never secret values or request bodies. */
  data: Record<string, unknown>;
  createdAt: Instant;
}

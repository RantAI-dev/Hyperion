// Wire types of the SCIM admin endpoints on the REST API (docs/api.md). The protocol routes under
// `/scim/v2` speak SCIM's own shapes and are not driven through this SDK.
import type { Id, Instant } from "./identity";

/** A per-org bearer token an identity provider uses at `/scim/v2`. `token` is shown once. */
export interface ScimToken {
  id: Id;
  orgId: Id;
  name: string;
  prefix: string;
  lastUsedAt: Instant | null;
  revokedAt: Instant | null;
  createdAt: Instant;
  updatedAt: Instant;
}

/** The response of `POST /v1/orgs/{orgId}/scim/tokens`; `token` never appears again. */
export interface ScimTokenCreated {
  scimToken: ScimToken;
  token: string;
}

export interface ScimTokenInput {
  name: string;
}

/** The Hyperion role a SCIM group grants; `null` means the group maps to no role. */
export type ScimGroupRole = "admin" | "member" | "viewer";

/** One SCIM group and the role it grants, as the admin list and mapping endpoint return it. */
export interface ScimGroupMapping {
  id: Id;
  externalId: string | null;
  displayName: string;
  role: ScimGroupRole | null;
  memberCount: number;
  createdAt: Instant;
  updatedAt: Instant;
}

export interface ScimGroupRoleInput {
  role: ScimGroupRole | null;
}

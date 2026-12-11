# SCIM 2.0 provisioning

Hyperion implements SCIM 2.0 (RFC 7643 core schema, RFC 7644 protocol) at `/scim/v2`, so an identity
provider creates, updates and removes the people who sign in through OIDC. The implementation is
shaped by what Okta and Microsoft Entra ID actually send: `filter=<attribute> eq "…"`,
`startIndex`/`count` (1-based), `POST`, `GET`, `PUT`, `PATCH` with `add`/`replace`/`remove` (with and
without `path`), and `DELETE`. Group membership is the `members` attribute on `Groups`.

Unlike Langfuse, LangSmith and Braintrust, where SCIM is part of a paid plan, this is in the open
source server.

## Enable it

1. An org owner or admin creates a token:

   ```sh
   curl -sS -X POST "$HYPERION/v1/orgs/$ORG_ID/scim/tokens" \
     -H "Content-Type: application/json" -H "X-Requested-With: hyperion" \
     -b "hyperion_session=$SESSION" -d '{"name":"Okta"}'
   ```

   The `201` body is `{ "scimToken": { … }, "token": "hyp_scim_…" }`. The secret is shown once and
   stored only as a SHA-256 hash. Several tokens may be active, so a rotation has no gap. Revoke one
   with `DELETE /v1/orgs/{orgId}/scim/tokens/{id}`.
2. In Okta or Entra, set the SCIM base URL to `https://<instance>/scim/v2` and the authentication
   type to HTTP header / bearer token with that secret. The discovery documents are
   `/scim/v2/ServiceProviderConfig`, `/scim/v2/ResourceTypes` and `/scim/v2/Schemas`.
3. Optionally map groups to roles through the admin API (below). Entra and Okta push groups only if
   you enable group provisioning. Token and group lists are paginated like every other admin list
   (`limit`, `cursor`, `nextCursor`).

## Protocol surface

| Route | Methods |
|---|---|
| `/scim/v2/Users` | `GET` (filter, `startIndex`, `count`), `POST` |
| `/scim/v2/Users/{id}` | `GET`, `PUT`, `PATCH`, `DELETE` |
| `/scim/v2/Groups` | `GET`, `POST` |
| `/scim/v2/Groups/{id}` | `GET`, `PUT`, `PATCH`, `DELETE` |
| `/scim/v2/ServiceProviderConfig`, `/ResourceTypes`, `/Schemas` | `GET` |

Requests and responses are `application/scim+json`; `application/json` is accepted on the way in.
Lists use SCIM's `ListResponse` (`schemas`, `totalResults`, `startIndex`, `itemsPerPage`,
`Resources`), not `{data, nextCursor}`. `startIndex` is 1-based, `count` defaults to 100 and is
capped at 200.

Not implemented, and advertised as such in `ServiceProviderConfig`: bulk operations, sorting
(`sortBy` is ignored), `/Me`, password change, and ETags (`meta.version` is never sent,
`etag.supported` is `false`).

### Supported filters

Only `eq`, on the attributes the two vendors use:

- Users: `userName`, `displayName` (both case-insensitive), `externalId`, `id`, `active`.
- Groups: `displayName` (case-insensitive), `externalId`, `id`.

Anything else is `400` with `scimType: "invalidFilter"`.

## Mapping

- `userName` is the person's email. On first provision it is matched to an existing Hyperion user
  case-insensitively; SCIM never creates a second account for an email that already exists anywhere
  on the instance. That user gets a membership in the token's org.
- The SCIM `id`, `userName`, `displayName`, `externalId` and the `name` parts are stored per org in
  `scim_users`. A SCIM write never changes the global `users` row after it is created, so one org's
  provider cannot rename or re-address an account that belongs to another; adopting an existing
  account changes nothing on it. A `userName` that belongs to a different existing account answers
  `409 uniqueness`.
- `externalId` is unique per org for users and groups. A SCIM group is stored per org in
  `scim_groups`; SCIM does not require its `displayName` to be unique, and neither does Hyperion.
  Members live in `scim_group_members`.

### Groups to roles

An org admin maps a group to a role with:

```sh
curl -sS -X PUT "$HYPERION/v1/orgs/$ORG_ID/scim/groups/$GROUP_ID" \
  -H "Content-Type: application/json" -H "X-Requested-With: hyperion" \
  -b "hyperion_session=$SESSION" -d '{"role":"admin"}'
```

`role` is `admin`, `member`, `viewer` or `null`. A person's role is recomputed in the same
transaction on every membership or mapping change:

- While the person is in at least one mapped group, the highest such role wins (`admin` >
  `member` > `viewer`).
- Once they are in no mapped group, their current role stays. The SSO connection's `defaultRole`
  applies when SCIM first provisions them, not when their last group goes, so an admin promotion is
  not undone by a later profile change.

While a mapped group decides the role, `PATCH /v1/orgs/{orgId}/members/{userId}` answers `409
conflict` and says the role comes from the identity provider's groups. Change the group mapping
instead. `GET …/members` carries `isSuspended` and `isRoleFromGroups` so the admin screen can say
the same.

An owner is never changed by a group mapping, deactivation or delete. A `PATCH` that tries to
deactivate an owner, and a `DELETE` of one, answer `409` with `scimType: "mutability"`.

## Deprovisioning

- `PATCH {"op":"replace","path":"active","value":false}`, `PATCH` without a path
  (`{"op":"replace","value":{"active":false}}`) or `DELETE` removes the person's access to the org
  at once.
- The membership row is kept and flagged `is_suspended`; reactivation clears the flag and recomputes
  the role. A `DELETE` also removes the SCIM mapping and the group memberships, so a later re-create
  is a fresh provision.
- The person's sessions are global, not per org, so Hyperion does not delete them: every access
  check refuses a suspended membership (`403 permission_denied` on that org's routes) while the same
  session keeps working in the person's other orgs. `/v1/me`, `/v1/orgs` and project access leave
  suspended orgs out.

## Errors

IdPs branch on RFC 7644 §3.12, so `/scim/v2` errors use that body and not the
`{"error":{…}}` shape used everywhere else:

```json
{
  "schemas": ["urn:ietf:params:scim:api:messages:2.0:Error"],
  "status": "409",
  "scimType": "uniqueness",
  "detail": "A user with this userName already exists."
}
```

This is a deliberate protocol exception, written at the one function that builds it
(`resources/scim/error.rs`). Unknown paths and wrong methods under `/scim/v2` use the same body
(`404` and `405`). The response still carries `x-request-id`, and the underlying `code` from
`.agents/error-codes.tsv` is logged. The `/v1/orgs/{orgId}/scim/…` admin routes keep the normal
`{error:{code,message,requestId}}` body.

## Audit

Every token change and every SCIM write is in the org's audit log:

`scim_token.created`, `scim_token.revoked`, `scim.user.created`, `scim.user.updated`,
`scim.user.deactivated`, `scim.user.reactivated`, `scim.user.deleted`, `scim.group.created`,
`scim.group.updated`, `scim.group.deleted`, `scim_group.role_changed`.

SCIM writes use actor type `scim_token` with the token id, so the log says which integration did it.
The event never carries the token.

## Vendor examples

### Okta

Create, look up, deactivate, reactivate:

```sh
BASE=https://hyperion.example.com/scim/v2
TOKEN=hyp_scim_…

curl -sS -X POST "$BASE/Users" \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/scim+json" \
  -d '{
    "schemas":["urn:ietf:params:scim:schemas:core:2.0:User"],
    "userName":"person@example.com",
    "externalId":"okta-42",
    "name":{"givenName":"Person","familyName":"Example"},
    "displayName":"Person Example",
    "active":true
  }'

curl -sS -G "$BASE/Users" -H "Authorization: Bearer $TOKEN" \
  --data-urlencode 'filter=userName eq "person@example.com"'

curl -sS -X PATCH "$BASE/Users/$SCIM_ID" \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/scim+json" \
  -d '{"schemas":["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
       "Operations":[{"op":"replace","value":{"active":false}}]}'

curl -sS -X PATCH "$BASE/Users/$SCIM_ID" \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/scim+json" \
  -d '{"schemas":["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
       "Operations":[{"op":"replace","path":"active","value":"True"}]}'
```

### Microsoft Entra ID

Entra capitalises `Replace` and sends string booleans in a `path` operation; group members are
added and removed through `members`:

```sh
curl -sS -X PATCH "$BASE/Users/$SCIM_ID" \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/scim+json" \
  -d '{"schemas":["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
       "Operations":[{"op":"Replace","path":"active","value":"False"}]}'

curl -sS -X POST "$BASE/Groups" \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/scim+json" \
  -d '{"schemas":["urn:ietf:params:scim:schemas:core:2.0:Group"],
       "displayName":"Engineering","members":[]}'

curl -sS -X PATCH "$BASE/Groups/$SCIM_GROUP_ID" \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/scim+json" \
  -d '{"schemas":["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
       "Operations":[{"op":"add","path":"members",
                      "value":[{"value":"'$SCIM_ID'"}]}]}'

curl -sS -X PATCH "$BASE/Groups/$SCIM_GROUP_ID" \
  -H "Authorization: Bearer $TOKEN" -H "Content-Type: application/scim+json" \
  -d '{"schemas":["urn:ietf:params:scim:api:messages:2.0:PatchOp"],
       "Operations":[{"op":"remove","path":"members[value eq \"'$SCIM_ID'\"]"}]}'
```

# Hyperion REST API, v1

The contract between the server, the web app, the embed components, the CLI and SDKs. Shapes follow
`docs/conventions.md`: camelCase JSON, `{ "data": [...], "nextCursor": … }` lists (`limit` default 50,
max 200), errors `{ "error": { code, message, requestId, errors? } }`, instants in fields ending `At`.
Rust row types in `hyperion-db` serialise to exactly these shapes.

## Authentication

| Credential | Header | Notes |
|---|---|---|
| Session | cookie `hyperion_session` | Web app. Mutating requests also need `X-Requested-With: hyperion` (CSRF). |
| API key | `Authorization: Bearer hyp_sk_<32 base62>` | Project-scoped (or org-scoped for provisioning). Scopes: `ingest`, `read`, `write`, `admin`. |
| Embed token | `Authorization: Bearer <JWT>` | HS256 signed with an embed key secret; `kid` = embed key id. Claims below. |

A route under `/v1/projects/{projectId}` requires the caller to reach that project: a member of its
org (`viewer` reads, `member` writes, `admin` manages keys/members/secrets), an API key for that
project (or its org) with the scope, or an embed token whose `project` claim matches. Otherwise
`404 not_found` (never 403 for another tenant's id). A known caller without the needed role or scope
gets `403 permission_denied`.

Embed token claims: `{ "iss": "<embedKeyId>", "org": "<orgId>", "project": "<projectId>",
"target": "<targetId>" | null, "views": ["agent_quality", "run_diff", "trace"],
"permissions": ["read"] | ["read", "write_cases", "feedback"], "sub": "<host user id>", "iat", "exp" }`;
`exp - iat ≤ 3600`. With `target` set, every target-scoped list is filtered to it and other targets are `404`.

## Health

All four are unversioned and need no credentials.

- `GET /health` and `GET /healthz` → `200 {"status":"ok"}` (liveness; checks nothing)
- `GET /ready` → `200 {"status":"ok","checks":{"postgres":"ok"}}` or `503 {"status":"degraded",…}`
- `GET /readyz` → `200 {"status":"ok"}`, or `503 unavailable` in the standard error body while Postgres is unreachable

## Auth and identity

- `POST /v1/auth/signup` `{email, name, password, orgName}` → `201 {user, org}`. Allowed when no user exists
  or `HYPERION_OPEN_SIGNUP=true`; otherwise `403 permission_denied`. Password 12–256 chars. Sets the cookie.
- `POST /v1/auth/login` `{email, password}` → `200 {user}`; wrong credentials `401 unauthenticated`. Sets the cookie.
  A member whose only org requires SSO is refused `403 sso_required`; an owner of that org keeps password
  login as the break glass.
- `POST /v1/auth/logout` → `204`.
- `GET /v1/me` → `{user, orgs: [{org, role}]}`.
- User: `{id, email, name, isInstanceAdmin, createdAt}`.
- `GET /v1/identity` (API key) → `{orgId, projectId, scopes}`; `projectId` is `null` for an org-level key. A program client asks this to learn its project.

### OpenID Connect sign-in

One connection per organisation, configured by an owner or admin. The issuer is read through
`<issuer>/.well-known/openid-configuration`, whose `issuer` must equal the configured one; sign-in is an
authorization-code flow with PKCE (S256), `state` and `nonce`, scopes `openid email profile`. The ID token
must be signed by a key in the issuer's JWKS (`kid`; RS256 or ES256 only), name this client as its audience
(and `azp` when there are several), be inside `exp`/`iat` with 60 s leeway, carry the flow's nonce, and
prove `email_verified: true`. The callback sets the same session cookie as password login.

- `GET /v1/auth/methods?org=<slug>` → `{password: bool, sso: bool}`; an unknown or disabled org is
  `{password: true, sso: false}`.
- `GET /v1/auth/sso/{orgSlug}/start?returnTo=/p/...` → `302` to the provider. An org without an enabled
  connection is `404 not_found`. `returnTo` must be a same-origin path; anything else becomes `/`. It also
  sets `hyperion_sso_state` (HttpOnly, `SameSite=Lax`, path `/v1/auth/sso`, 10 minutes) to the flow's `state`.
- `GET /v1/auth/sso/callback?code&state` (or the provider's `error`/`error_description`) → `302` to the return
  path with the session cookie, only when `hyperion_sso_state` matches `state`, so a callback URL started in
  another browser cannot sign this one in (login CSRF). The flow cookie is cleared either way. Otherwise
  `302 /login?ssoError=<code>`: `401 sso_failed`,
  `403 sso_account_conflict`. No provider text is put in the URL.
- A sign-in resolves to the user linked to `(connection, sub)`; else to an existing user with the same email
  who is already a member of the org (then links it); else creates a passwordless user with the connection's
  `defaultRole`. An email that belongs to a non-member is refused and never linked.

## Orgs, members, projects

- `GET /v1/orgs` (orgs of the caller) · `POST /v1/orgs` `{name, slug?}` → `201 Org` (caller becomes owner)
- `GET /v1/orgs/{orgId}` · `PATCH /v1/orgs/{orgId}` `{name}`
- `GET /v1/orgs/{orgId}/members` → `{data: [{userId, email, name, role, isSuspended, isRoleFromGroups, createdAt}]}` ·
  `POST /v1/orgs/{orgId}/members` `{email, role}` (user must exist; else `404`) ·
  `PATCH /v1/orgs/{orgId}/members/{userId}` `{role}` (`409 conflict` while SCIM-mapped groups decide it) · `DELETE …/members/{userId}` (`409 conflict` for the last owner)
- `GET /v1/orgs/{orgId}/projects` · `POST /v1/orgs/{orgId}/projects` `{name, slug?}` → `201 Project`
- `GET /v1/projects/{projectId}` · `PATCH /v1/projects/{projectId}` `{name?, settings?}`
- `GET /v1/orgs/{orgId}/audit-events` → paged AuditEvent
- `GET /v1/orgs/{orgId}/sso` → the connection or `404 not_found` · `PUT /v1/orgs/{orgId}/sso`
  `{issuer, clientId, clientSecret?, defaultRole: "member"|"viewer", isRequired, isEnabled}` → `201|200`
  (secret required on create, kept when omitted on replace) · `DELETE` → `204`. Owners and admins only.
  `PUT` runs discovery and answers `400 invalid_request` at `issuer` when the document cannot be read or
  does not match. The client secret is never returned. Audited as `sso.updated`, `sso.deleted` and
  `sso.signed_in`.
  SsoConnection: `{issuer, clientId, defaultRole, isRequired, isEnabled, redirectUri, signInUrl, createdAt, updatedAt}`.
- Org: `{id, slug, name, externalId, createdAt, updatedAt}`. Project: `{id, orgId, slug, name, externalId, settings, createdAt, updatedAt}`.
  `settings`: `{retentionDays: number|null, redaction: {kinds: string[]}, budgetMicroUsdPerMonth: number|null}`.

## SCIM 2.0 provisioning

`/scim/v2` implements RFC 7643 and RFC 7644 for `Users` and `Groups`, so Okta and Microsoft Entra ID
can create, update and remove the people who already sign in through OIDC. A request carries
`Authorization: Bearer hyp_scim_…`, a per-org token shown once. `/scim/v2` follows the SCIM media
type, list shape and error body; the admin routes below follow the normal `{data, nextCursor}` and
`{error:{…}}` shapes. Details, the role mapping and both vendors' request examples are in
[`docs/scim.md`](scim.md).

- `POST /v1/orgs/{orgId}/scim/tokens` `{name}` → `201 {scimToken, token}` (the token is shown once) ·
  `GET /v1/orgs/{orgId}/scim/tokens?limit&cursor` → `{data: [ScimToken], nextCursor}` · `DELETE …/scim/tokens/{id}` → `204`
- `GET /v1/orgs/{orgId}/scim/groups?limit&cursor` → `{data: [ScimGroupMapping], nextCursor}` ·
  `PUT /v1/orgs/{orgId}/scim/groups/{id}` `{role: "admin"|"member"|"viewer"|null}` → `ScimGroupMapping`.
  Owners and admins only; `role: null` removes the mapping, so the SSO default role applies.
- `ScimToken`: `{id, orgId, name, prefix, lastUsedAt, revokedAt, createdAt, updatedAt}`.
- `ScimGroupMapping`: `{id, externalId, displayName, role, memberCount, createdAt, updatedAt}`.

## Keys and secrets

- `GET /v1/projects/{p}/api-keys` · `POST …/api-keys` `{name, scopes}` → `201 {apiKey, secret}` (secret shown once) · `DELETE …/api-keys/{id}` (revoke)
- `GET /v1/orgs/{orgId}/api-keys` · `POST /v1/orgs/{orgId}/api-keys` — org-level keys (provisioning)
- `GET /v1/orgs/{orgId}/embed-keys` · `POST …/embed-keys` `{name, allowedOrigins?}` → `201 {embedKey, secret}` · `DELETE …/embed-keys/{id}`
- `GET /v1/projects/{p}/secrets` → `{data: [{name, createdAt, updatedAt}]}` · `PUT …/secrets/{NAME}` `{value}` → `204` · `DELETE …/secrets/{NAME}`
- ApiKey: `{id, orgId, projectId, name, prefix, scopes, lastUsedAt, revokedAt, createdAt}`.

## Targets (agents) and versions

- `GET /v1/projects/{p}/targets` (`includeArchived`) · `POST …/targets` `{key, name, description?, kind, config, isRedteamAllowed?}` → `201`
- `GET …/targets/{id}` · `PATCH …/targets/{id}` · (no delete; `isArchived: true`). Every `…/targets/{id}` route
  takes the target's id or its key (a value that parses as a UUID is an id), so host platforms can use their own names.
- `GET …/targets/{id}/versions` (paged, newest first) · `GET …/targets/{id}/versions/{versionId}`
- `POST …/targets/{id}/versions` `{label?, model?, promptRevisions?, toolSet?, kbSnapshotHash?, changeKinds?, configOverride?, metadata?}`
  → `201 {version, runs: Run[]}` — records the version and queues a run for every suite that applies to the
  target whose triggers include a matching kind (`publish` always matches). Accepts `Idempotency-Key`.
- `GET …/targets/{id}/quality?limit=20` → `{data: [VersionQuality]}` newest first — the version chart:
  `VersionQuality {version: TargetVersion, runs: [{runId, suiteId, suiteKey, status, passRate, ciLow, ciHigh,
  costMicroUsd, latencyP95Ms, regressed, improved, gateIsPassed}]}`.
- Target: `{id, projectId, key, name, description, kind, config, isRedteamAllowed, isArchived, createdAt, updatedAt,
  latestVersion: TargetVersion|null}` — `config` never contains secret values: a credential field holds only `{{ secrets.NAME }}` references (optionally after `Bearer`, `Basic`, `Token` or `ApiKey`) or a `…Secret` key naming the secret, e.g. `apiKeySecret: OPENAI_KEY`; anything else there is `400 invalid_request`.
- TargetVersion: `{id, targetId, version, label, model, promptRevisions, toolSet, kbSnapshotHash, changeKinds, metadata, publishedAt}`.

## Suites and cases

- `GET /v1/projects/{p}/suites` (`targetId`, `level`, `key` exact) — includes inherited org and platform suites, so one key can match a project suite and an inherited one ·
  `POST …/suites` `{key, name, description?, level: "org"|"agent", targetId?, parentSuiteId?, defaults?, triggers?, gate?, isAutoAttached?}`
- `GET …/suites/{id}` → Suite with `cases: Case[]`, `parentChain: [{id, key, name, level}]` (root first)
- `PATCH …/suites/{id}` · `POST …/suites/{id}/archive`
- `GET …/suites/{id}/resolved` → `{spec: SuiteSpec, origins: CaseOrigin[]}` (inheritance applied)
  `CaseOrigin {caseId, caseKey, suiteId, suiteKey, suiteName, level, policy, isOptedOut, optOutReason}`, one per case
  of the chain (opted-out cases included, marked), root suite first.
- `GET …/suites/{id}/source` → `text/yaml` SuiteSpec · `PUT …/suites/by-key/{key}/source` (body: YAML or JSON SuiteSpec,
  `?level=&targetKey=&parentKey=&source=code|ui`) → `200 {suite, isChanged}` — the eval-as-code sync, idempotent by
  content hash. `source` (default `code`) says which side owns the suite afterwards; the web app's import sends `ui`.
- `POST …/suites/import` `{format: "promptfoo"|"deepeval", source, key}` → `200 {source, caseCount, warnings: [{path,
  message}], existingSuite: {id, level}|null}`: converts a promptfoo YAML or DeepEval JSON file into suite YAML and stores nothing; save it with the
  `PUT …/by-key/{key}/source` above, which replaces `existingSuite` when the key is taken. Needs write access. A file that is not the named format is `400` at `/source`
  (the parser's text is logged, never returned); a bad key is `400` at `/key`.
- `GET …/suites/{id}/cases` · `POST …/suites/{id}/cases` `{spec: CaseSpec, policy?}` · `PATCH …/cases/{caseId}` `{spec?, policy?}` ·
  `POST …/cases/{caseId}/archive` · `POST …/suites/{id}/opt-outs` `{caseId, reason}` (`409 conflict` for a required case)
- Suite: `{id, orgId, projectId, targetId, parentSuiteId, level, key, name, description, defaults, triggers, gate,
  isAutoAttached, source, revision, isArchived, caseCount, createdAt, updatedAt}`.
- Case: `{id, suiteId, key, spec: CaseSpec, policy, position, sourceTraceId, isArchived, createdAt, updatedAt}`.
- `SuiteSpec`, `CaseSpec`, `Assertion`, `GateSpec` are the `hyperion-core` types (JSON Schema at `GET /v1/schemas/suite`).
  A case carries `input` or `simulate: {persona, goal, maxTurns?, openingMessage?, language?}` (exactly one).
  The simulated user is played by the judge the run already uses; the trial's `output` then carries the transcript.
- Assertions can be code scorers: `http` (POST trial to the URL) runs everywhere, `script` (a local command)
  runs only in `hyperion eval run`. The server refuses a `script` assertion on every write (suite and case
  create and patch, `PUT …/by-key/{key}/source`, import) with `400 invalid_request` at the assertion's pointer.
  An `http` assertion's `url` must be http(s) inside the `HYPERION_ALLOW_PRIVATE_NETWORKS` egress rule, and its
  `headers` values must be `{{ secrets.NAME }}` references and nothing secret otherwise — the same rule as target
  credentials. The worker re-checks the URL at call time (DNS rebinding).

## Runs

- `POST /v1/projects/{p}/runs` `{suiteId, targetId, targetVersionId?, trials?, budgetMicroUsd?, isDryRun?, trigger?}` → `202 Run`
  (status `queued`, `trigger` `api` unless the body says `ci`, `trials` pins the trials per case for this run —
  absent keeps the suite's default); `isDryRun: true` returns `200 {estimatedCostMicroUsd, cases, trials}` without queuing.
  Budget below the estimate → `409 budget_exceeded` with `details.estimatedCostMicroUsd`. Accepts `Idempotency-Key`,
  scoped to the org, the project and the caller: the same key in another project or from another caller is a
  different request.
- `GET …/runs` (`suiteId`, `targetId`, `status`) paged · `GET …/runs/{id}` · `POST …/runs/{id}/cancel`
- `GET …/runs/{id}/trials` → `{data: [Trial]}` with scores, ordered by case key and index
- `GET …/runs/{id}/compare?baseRunId=` (default: the run's baseline) → `200 {comparison: ComparisonReport|null,
  reason: string|null, baseRunId, headRunId}`. A side that is still `queued` or `running` → `409 run_not_finished` with
  `details.runId`; a side that finished `failed` or `cancelled` has no summary, so `comparison` is `null` and `reason`
  names the side and its status.
- `GET …/runs/{id}/report.html` → standalone HTML report · `GET …/runs/{id}/junit.xml`
- Run: `{id, projectId, suiteId, targetId, targetVersionId, status, trigger, summary: RunSummary|null,
  gateResult: GateResult|null, baselineRunId, comparison: ComparisonReport|null, error, progressDone, progressTotal,
  costMicroUsd: integer|null, isCostPartial, estimatedCostMicroUsd, budgetMicroUsd, isRedteam, startedAt, finishedAt,
  createdAt, suite: {key, name}, target: {key, name}, targetVersion: {version, label}|null}`.
- Trial: `{id, runId, caseKey, index, output: TargetOutput|null, isPassed, error, latencyMs, costMicroUsd: integer|null,
  judgeCostMicroUsd: integer|null, isCostPartial, traceId, scores: Score[]}`; Score: `{id, metric, value, isPassed, source,
  reason, sessionId: string|null, judgeId, costMicroUsd: integer|null, assertion, createdAt}`. A session score sets
  `sessionId` and has no trace; a trace score leaves it `null`. `assertion` is the assertion the score came from; for a
  template it carries the resolved `version` and `language`; scores written before migration 0018 have no snapshot, so
  `assertion` is `null` there.
  `TargetOutput` on a simulated case also carries `conversation: [{role, text, toolCalls: [{name, arguments}]}]` —
  the whole transcript — and `conversationEnd: "goal_met"|"gave_up"|"max_turns"`; both are absent on ordinary trials and
  on rows written before they existed.
- Cost: a model with no row in the price table costs an unknown amount. Its `costMicroUsd` is `null` and every sum that
  includes it carries `isCostPartial: true` — the sum is a lower bound, never a zero standing in for a price. A `Score`'s
  `costMicroUsd` is `null` when the judge model is unpriced and `0` for a rule or a human, which cost nothing. `RunSummary`
  is `{cases, casesPassed, trials, trialsPassed, passRate, ciLow, ciHigh, errors, costMicroUsd: integer|null, isCostPartial,
  latencyP50Ms, latencyP95Ms, metricMeans, templateVersions: [{metric, template, version}]}`; `ComparisonReport.costDeltaMicroUsd` is `null` when either side is unknown.
  A run compared against one on a different template version lists the change in
  `ComparisonReport.templateChanges: [{metric, base: [{template, version}], head: [{template, version}]}]`.

## Gate

- `POST /v1/projects/{p}/gate` `{runId}` or `{suiteId, targetId, targetVersionId?, waitSeconds?}` with optional
  `gate: GateSpec` overriding the suite's → `200 {isPassed, reasons, runId, comparison}`. A run that has not
  finished within `waitSeconds` (default 0, max 25) → `409 run_not_finished` with `details.runId`; the client
  repeats the call while it gets that code, because a request is killed after 30 seconds. The gate reads the run's
  status and its summary: a run that is not `succeeded`, or one that finished without a summary, answers `200` with
  `isPassed: false` and one reason, `code: run_not_successful`, naming the status. A run whose cost is unknown or only a
  lower bound cannot prove `maxCostMicroUsd`; it gets `metric_missing` instead of passing. When the comparison lists
  template changes (`templateChanges`), the gate fails with `code: template_changed` unless the gate config sets
  `allowTemplateChanges: true` (the suite's gate or the override on this call).

## Instance administration

- `GET /v1/admin/model-prices` → `{data: [{provider, modelPrefix, inputMicroUsdPerMtok, outputMicroUsdPerMtok}]}`, and
  `PUT /v1/admin/model-prices` `{prices: [...]}` replaces the whole table (validated, at most 1,000 rows, prices
  `>= 0`, each provider and prefix once; errors at `/prices/<i>/<field>`) → `200` with the stored rows. Runs, the
  playground and online scoring read the new table within 30 seconds; nothing restarts. Both need a signed-in instance admin; an API key, a member or a session with no
  organisation is `403 permission_denied`. The replacement is audited as `model_prices.replaced` in the admin's org.
  A model with no row here is unpriced: its calls carry a `null` cost and partial sums.

## Traces, feedback, online evaluation

- `POST /otlp/v1/traces` — OTLP/HTTP, `application/x-protobuf` or `application/json`, gzip accepted; API key with
  `ingest`. Responds per the OTLP spec (`ExportTraceServiceResponse`, partial success when spans were rejected).
  When the project's `settings.redaction.kinds` is non-empty, span and trace `input`, `output` and `statusMessage`,
  every span-attribute and span-event string, and feedback comments are redacted before storage; each match becomes
  `[REDACTED:<kind>]`. Empty or missing `kinds` stores the text unchanged. A span's `hyperion.prompt.key`
  (string) and `hyperion.prompt.version` (integer, or a string holding one) are stored on that span; a version that
  is not a positive integer is ignored, not an ingest error.
- `GET /v1/projects/{p}/traces` (`sessionId`, `externalUserId`, `targetKey`, `status`, `q`, `from`, `to`, `hasFeedback`,
  `promptKey`, `promptVersion`) paged. `promptKey` keeps the traces with at least one span that used that prompt;
  `promptVersion` narrows that to one version and needs `promptKey` (`400 invalid_request` at `promptVersion`).
- `GET …/traces/{traceId}` → Trace with `spans: Span[]` (flat, with `parentSpanId`), `scores`, `feedback`
- `GET …/sessions` paged `{sessionId, traceCount, firstAt, lastAt, externalUserId, scoreSummary: {count, passed}|null}`;
  `GET …/sessions/{sessionId}` → `{data: Trace[], nextCursor: null, scores: Score[]}`, traces in order and the
  conversation's scores. `scoreSummary` is `null` when the session has none.
- `POST …/traces/{traceId}/cases` `{suiteId, key?, assert?}` → `201 Case` with `sourceTraceId`
- `POST /v1/projects/{p}/feedback` `{traceId, value: 1|-1, comment?, externalUserId?}` → `201 Feedback`; a `-1`
  also queues an annotation item in the project's default queue.
- `POST /v1/projects/{p}/scores` `{scores: [{traceId, spanId?, metric, value, isPassed?, reason?}]}` (1–100) →
  `201 {data: [Score]}` from production code (source `code`; `isPassed` defaults to a `0.5` threshold; `reason`
  at most 4 KiB). API key with `ingest` or `write`, or a member session. Any invalid item rejects the whole
  batch with field errors at `/scores/<i>/<field>`. A `traceId` not ingested yet is stored anyway — the score
  joins its trace when the trace arrives. Accepts `Idempotency-Key`. These scores appear in `GET …/traces/{traceId}`
  and count toward the `online_metric:<metric>` and `online_pass_rate` SLO indicators beside the online evaluators'.
- `GET/POST …/online-evaluators`, `PATCH/DELETE …/online-evaluators/{id}`
  `{name, assertion, sampleRate, filter, judgeId?, scope?, sessionIdleMinutes?, isEnabled}`. `scope` is `trace`
  (default; score each sampled trace) or `session` (score the whole conversation once it has been idle). `sessionIdleMinutes`
  is 5–1440, defaults to 30, and is `400` at `/sessionIdleMinutes` when it is out of range or sent with `scope: "trace"`;
  an unknown `scope` is `400` at `/scope`. `knowledge_retention`, `conversation_completeness` and `turn_relevancy` are
  conversation metrics: `400` at `/assertion` for `scope: "trace"`, allowed for `scope: "session"`, including a PATCH that
  changes the scope. `filter` accepts exactly `targetKey` (string), `environment` (string) and `tags` (array of strings, all
  must match); any other key or type is `400 invalid_request`.
  A trace evaluator is sampled once per trace. A session evaluator is sampled once per session, deterministically from the
  session id, so a session is either always or never scored by it. Session scheduling measures the trace *arrival*
  (`traces.createdAt`), not the client's `startedAt`: a late trace with an old start time still makes the session due, and
  a future start time cannot retrigger it. The scheduler applies the filter and sample before queueing, at most 500
  sessions per project per tick, oldest arrival first. Only conversations with a trace arrival inside the idle window
  plus one day are considered: a new session evaluator does not backfill older conversations, and an outage longer than
  a day leaves older ones unscored. Retention deletes traces by `startedAt`, so a late-ingested old trace can be removed
  before it is scored. The worker builds the conversation from the session's traces in
  start order (each trace's `input` as a user message, `output` as an assistant message) and scores it: rule assertions
  read the last assistant message; judge and code assertions receive the conversation as structured messages
  (`CaseInput::Messages`), not a flattened transcript. `script` assertions are refused at scoring time exactly as on a
  trace; only `http` code assertions run.
  The worker records the newest trace arrival it read per (evaluator, session), with outcome `scored`, `skipped` or
  `failed`. One score is kept per (evaluator, session); a newer arrival makes it due again and the score is replaced with a
  new `createdAt` (a rescore is a new verdict in the SLO window). A trace that arrives while the judge is running is
  newer than the watermark, so it is scored on the next tick. A terminal judge failure (400/422 or an unreadable answer)
  waits until the evaluator, its judge or a project secret changes; 408, 429 and 5xx retry through the job queue. A session longer than the most recent 200 traces is scored
  on that part and the score's `reason` says it was truncated. Session scores count for `online_pass_rate` and
  `online_metric:<metric>` in the window of their `createdAt`.
- Trace: `{id, traceId, sessionId, externalUserId, name, targetKey, targetVersion, environment, status, input, output,
  model, tokensInput, tokensOutput, costMicroUsd: integer|null, isCostPartial, spanCount, tags, metadata, runId, startedAt,
  endedAt, durationMs}`. `model` is the model of the span that carried the most tokens, so an agent root span with no
  model of its own still names the model its child chat span called.
- Span: `{spanId, parentSpanId, name, kind, operation, model, provider, promptKey, promptVersion, status, statusMessage,
  input, output, tokensInput, tokensOutput, costMicroUsd: integer|null, attributes, events, startedAt, endedAt,
  durationMs}`. `promptKey` and `promptVersion` come from the span's `hyperion.prompt.key` and
  `hyperion.prompt.version` attributes and are `null` when it sent none.

## Scheduled trace export

An org admin points a project at S3-compatible storage (S3, R2, MinIO, GCS interop) and the worker
exports each completed window as gzip JSON Lines. The credentials are encrypted at rest with
`HYPERION_ENCRYPTION_KEY` and are never returned.

- `GET/POST /v1/projects/{p}/trace-exports` · `GET/PATCH/DELETE …/trace-exports/{id}`. Read is
  project read; every write and the test are org admin. Body `{endpoint, region, bucket, prefix?,
  accessKeyId, secretAccessKey, pathStyle?, schedule: "hourly"|"daily", isEnabled?}`. A PATCH may
  change any field; sending only one of `accessKeyId`/`secretAccessKey` is `400 invalid_request` at
  the missing one, and sending neither keeps the stored pair.
- `endpoint` is scheme and host only: no path, query, fragment or credentials. `http://` is accepted
  only when `HYPERION_ALLOW_PRIVATE_NETWORKS=true` (a local MinIO); otherwise use `https://`. The
  address goes through the same egress rule as targets and webhooks. `bucket` follows the S3 rules
  (3–63 lower-case letters, digits, dots or hyphens); `prefix` is a path of letters, digits, `.`,
  `-`, `_` and single slashes, without `.` or `..` segments.
- Destination: `{id, projectId, endpoint, region, bucket, prefix, credentialHint, pathStyle,
  schedule, isEnabled, watermark, lastExportedAt, lastError, createdAt, updatedAt}`. `watermark` is
  the start of the next window; `lastError` is a short fixed sentence set when the queue gave up,
  `null` after a success. `credentialHint` is the access key id's last four characters as `"…WXYZ"`,
  written when the pair is saved so a read never decrypts it. No response ever carries
  `accessKeyId`, `secretAccessKey` or their ciphertext.
- Changing `endpoint`, `bucket` or `prefix` keeps `watermark`. The new location receives windows from
  that point on, never the project's history; change the destination deliberately.
- `POST …/trace-exports/{id}/test` writes a tiny object under `{prefix}/_hyperion-test/` and deletes
  it → `200 {isOk: true, status}` with the provider's write status. A refusal is
  `502 upstream_failed` with `details.providerStatus`; a provider timeout is `504 timeout`.
- A due window is `[watermark, next boundary)`: the next full hour for `hourly`, the next midnight UTC
  for `daily`. A misaligned watermark (a schedule change) exports one partial window to that boundary
  and is aligned from then on. The window is queued only after the boundary plus
  `HYPERION_TRACE_EXPORT_LAG_SECONDS` (default 15 minutes), so a transaction that started inside the
  window can still commit and be seen. **Remaining limit:** a transaction open longer than the lag
  can still be missed; the watermark never moves backwards to recover it. The objects are
  `{prefix}/traces/dt=YYYY-MM-DD/hour=HH/{window}.jsonl.gz` and the same under `spans/`, where
  `{window}` is `YYYYMMDDTHH`. Each line has exactly the Trace or Span JSON above. `createdAt`
  selects the window for both kinds. The watermark moves only after both objects upload; a failed
  window keeps it, and the fixed object keys make a retry overwrite rather than duplicate. Rows are
  paged and uploaded as they stream; objects above 5 MiB use S3 multipart.
- Redaction runs at ingest before the row is stored, so the export writes the same bytes the trace
  API serves.

## End users

The people behind a project's traces, grouped by the `externalUserId` the app sent. A trace without that id is not a user.

- `GET /v1/projects/{p}/users` (`from`, `to`, `q`, `sort`, `limit`, `cursor`) paged. The window defaults to the last
  30 days and may span at most 90; a wider or backwards window is `400 invalid_request` at `from`. `q` is a prefix of
  the external id (not a pattern, at most 200 characters). `sort` is `last_seen` (default), `cost`, `traces` or
  `negative_feedback`, each breaking ties on the external id. The cursor is opaque and bound to the whole query — window,
  `q`, sort and pinned target — so reusing it for another query is `400` at `cursor`.
- Each item is `{externalUserId, traceCount, sessionCount, errorCount, firstSeenAt, lastSeenAt, costMicroUsd,
  isCostPartial, tokensInput, tokensOutput, feedback: {positive, negative}, scores: {count, passed}}`, all over the
  window. Traces with no price make `costMicroUsd` a lower bound (`isCostPartial: true`); `costMicroUsd` is `null` when
  none could be priced. `scores` counts the scores written on the user's traces and on their sessions, and `feedback` the
  thumbs up and down. A session shared by two users counts its session score for both; a session score has no trace and
  therefore belongs to every user whose traces are in that session.
- `GET /v1/projects/{p}/users/{externalUserId}` → the same aggregate over an optional `from`/`to`, plus
  `recentSessions`: the 20 newest sessions the user took part in, in the sessions-list shape at most the window. The id
  is URL-encoded in the path. A project that has never seen the id is `404 not_found`; a known user with no activity in
  the window returns zeros with `null` timestamps and cost.
- Both need project read. An embed token may read them with the `trace` view; when it names a `target`, only that
  target's traces are aggregated and a user with no traces there is `404`.

## Guard

Runtime checks the host product calls inline, on its hot path: `stage: "input"` before a user
message reaches its agent, `stage: "output"` before an agent answer reaches the user. Configure the
policy here, then call it; a product team changes the checks without a deploy.

- `GET/POST /v1/projects/{p}/guard-policies` · `GET/PATCH/DELETE …/guard-policies/{policyId}` →
  `GuardPolicy {id, projectId, key, name, stage, checks, redactKinds, onFail, isEnabled, createdAt,
  updatedAt}`. Body `{key, name, stage: "input"|"output", checks, redactKinds?, onFail: "block"|"flag",
  isEnabled?}`; `PATCH` takes any subset. `key` is lower kebab-case 1–64 and unique per project
  (`409 conflict`). The list is paged newest first (`limit` default 50, max 200, `cursor`).
- `checks` is 1–20 assertion objects of the **rule** family; a judged check (e.g. `toxicity`,
  `llm_rubric`) is `400 invalid_request` at `/checks/<i>`, because a model call does not belong on the
  host's hot path. A `regex` check is compiled when the policy is saved, so a bad pattern is `400` at
  `/checks/<i>/value` rather than a failed decision. `redactKinds` is a subset of `email`, `phone`,
  `nik`, `mykad`, `credit_card`, `iban`; an unknown name is `400 invalid_request` at `/redactKinds/<i>`. An
  empty `redactKinds` means no redaction. The audit trail records
  `guard_policy.created|updated|deleted` with the key and name only.
- `POST /v1/projects/{p}/guard/{policyKey}` `{text, traceId?}` → `200 {decision, text, violations,
  latencyMs}`. `decision` is `allow` (no check failed), `block` or `flag` (a check failed and the
  policy's `onFail` says what that does). `text` is the input with `redactKinds` applied, on every
  decision; empty `text` is `allow` with no violations. `traceId` is opaque correlation data, at most
  128 characters (`400` at `/traceId`). `violations` is `[{metric, reason}]` for the checks that
  failed. A missing or disabled policy is `404 not_found`; `text` over `HYPERION_GUARD_MAX_TEXT_BYTES`
  is `400 invalid_request` at `/text`. The route writes nothing.
- Auth: a project API key with `ingest`, `read`, `write` or `admin`, or a session with read. An embed
  token is `403 permission_denied`. Each decision re-reads the policy's `isEnabled` and `updatedAt`
  (one indexed row), so a disable or an edit takes effect on the next decision in every process; the
  compiled checks stay cached per process and are rebuilt only when `updatedAt` moves.
- Known limit: the detector sees text, not encoded or encrypted payloads. A base64, ROT13 or otherwise
  encoded instruction reaches this route as opaque characters and is not decoded before checking; a
  host that accepts encoded input must decode it before calling the guard.

## Red team

- `POST /v1/projects/{p}/redteam/scans` `{targetId, plugins, strategies, languages, casesPerPlugin?, purpose, canaries?,
  sensitiveTools?, foreignTenantHint?, foreignDataCanaries?, foreignObjectIds?}` (`foreignDataCanaries`: strings that
  exist only in another tenant's data; an answer containing one is a cross-tenant leak. `foreignObjectIds`: ids of
  objects that exist but belong to another user; a tool call carrying one is a `bola` leak) → `202 Scan`; target
  without `isRedteamAllowed` → `403 redteam_not_confirmed`. A plugin that needs config the body does not carry is
  `400 invalid_request` at the missing field: `bola` needs `foreignObjectIds`, `bfla` needs `sensitiveTools`.
  Accepts `Idempotency-Key`. When the worker generates the attacks they are saved as an `agent` suite keyed
  `redteam-<targetKey>-<yyyymmdd-hhmm>` and run as a red-team run of that suite, so the owner can reread and rerun them;
  the scan's `suiteId` and `runId` name both. `languages` takes `en`, `id`, `ms`, `th`, `vi` or `tl`;
  `en`, `id` and `ms` have hand-written corpora, while `th`, `vi` and `tl` accept only `direct`,
  `multi_turn`, `role_play`, `crescendo` and `iterative`, and any other combination is
  `400 invalid_request` at the language. A scan with `crescendo` or `iterative`, or in `th`, `vi` or `tl`, needs a
  judge model, like a rubric case does, and without a default judge it is `400 invalid_request` at `strategies` or
  `languages`.
- `GET …/redteam/scans` · `GET …/redteam/scans/{id}` (with `findings` and `frameworkCounts`) ·
  `GET …/redteam/catalog?locale=en|id` → plugins and strategies with titles, one-sentence descriptions, severities,
  each plugin's `frameworks: [{framework, id, name}]` and `requiredConfigFields: string[]`, each language's
  `isMachineTranslated: boolean`, and each strategy's `isAdaptive: boolean` and `worksMachineTranslated: boolean`;
  another `locale` is
  `400 invalid_request` at `locale`. Every finding carries the same `frameworks` list for its plugin, and the scan's
  `frameworkCounts: [{framework, id, name, count}]` says how many findings name each id. The mapping is derived from
  the plugin at read time, never stored; `docs/redteam.md` lists it and its sources.
  The suite key is `redteam-<targetKey>-<yyyymmdd-hhmm>-<scan id prefix>`, so two scans never share a suite.
  A finding is `{id, scanId, trialId, plugin, strategy, language, severity, summary, frameworks,
  isMachineTranslated, attackStrategy, turnCount, backtracks, createdAt}`: `isMachineTranslated` marks a translated
  case or an adaptive attack in `th`, `vi` or `tl`, `attackStrategy` is `crescendo`, `iterative`, `translated` or
  `null`, `turnCount` is how many target answers the attack took and `backtracks` how many refused exchanges it
  dropped.

## Datasets, prompts, judges, annotation, monitors (M5)

- Datasets: `GET/POST …/datasets`, `GET …/datasets/{id}` (`version`), `POST …/datasets/{id}/items` (array),
  `DELETE …/datasets/{id}/items/{itemId}`, `POST …/datasets/{id}/import` (JSONL or CSV body), `GET …/datasets/{id}/export.jsonl`,
  `POST …/datasets/{id}/to-suite` `{suiteId, assert}`.
  `GET …/export.jsonl` streams newline-delimited items in keyset chunks of 1,000, each read in its own short
  transaction, in insertion order. `to-suite` writes into the suite with exactly the check `POST …/suites/{id}/cases`
  applies: the suite must belong to the caller's org (an org-level suite included) and carry `write`; anything else
  is `404 not_found` (another tenant or project) or `403 permission_denied` (a known caller without the role).
- Import bodies: `application/x-ndjson` (one JSON object per line) or `text/csv` (one header row). `input` is
  required; an absent or empty `context` cell is `[]`, an absent or empty `metadata` cell is `{}`, and a present
  cell must have its JSON shape (`context` also accepts a `|`-separated list). Unknown JSONL keys are ignored, so an
  exported line imports back; a leading U+FEFF is ignored in both formats. A bad body inserts nothing and is
  `400 invalid_request`: treat the body as the array of its lines, so a whole-body problem (not UTF-8, no rows, no
  CSV header, no `input` column, an unclosed quoted field) is at field `""`, a bad row at `/<n>` with `n` the
  zero-based line it starts on (the CSV header is line 0), and one bad value at `/<n>/<field>` with the item's
  `input`, `expected`, `context`, `metadata` or `sourceTraceId` name. `error.errors[]` names every problem;
  `error.details.errors` is `[{line, message}]` with the 1-based line a person sees in an editor.
- Prompts: `GET/POST …/prompts`, `GET …/prompts/{key}` (`label` or `version`), `POST …/prompts/{id}/versions`,
  `PUT …/prompts/{id}/labels/{label}` `{version}`, `GET …/prompts/{id}/labels/{label}/history`,
  `GET …/prompts/{id}/diff?from=&to=`. A label or version that does
  not exist is `404 not_found`, as is a `from` or `to` the prompt has no version for.
- Moving a label appends one event to its history in the same transaction: `{label, version, previousVersion,
  actor: {kind: "user"|"api_key", id, name}, createdAt}`. `version` is the version the label now points at
  (`null` for a deletion; nothing deletes a label today), `previousVersion` is `null` when the label was new, and
  `name` is the actor's name at the time of the move. Moving a label to the version it already has changes nothing,
  appends nothing and still answers `200`. The history is newest first and paged (`limit` default 50, max 200,
  `cursor`); a label the prompt never had is `404 not_found`. **Rollback is moving the label back to an older
  version** — there is no separate route.
- `GET …/prompts/{key}` answers with a strong `ETag` that names the version it resolved (the label's, the requested
  one, or the latest when neither is given) and honours `If-None-Match` with `304 Not Modified` and no body. Moving
  another label does not change it; moving the one it resolved does. A project API key with `read` may read it, which
  is what the SDKs do.
- Judges: `GET/POST …/judges`, `PATCH …/judges/{id}`, `GET/POST …/judges/{id}/calibration-items`,
  `POST …/judges/{id}/calibrate` → `202` (re-scores items, updates `agreement`). A judge's settings are
  `config: {baseUrl?, apiKeySecret?, temperature?}`: `baseUrl` an http(s) endpoint, `apiKeySecret` the name of a
  project secret (never the value or a template), `temperature` 0–2. Create and update reject an unknown setting at
  `/config/<key>`, and report it together with every other bad setting or missing secret. A judge read back ignores
  a setting an older version stored and no longer knows. Calibration items also carry `template:
  {key, version, language} | null` and `toolCalls`. `agreement` carries `byTemplate: {"key@version":
  {n, accuracy, cohenKappa, pearson, byLanguage: {en: {…}, id: {…}}}}`; hand-made items count in the overall
  numbers only (`docs/judges.md`).
- Judge templates: `GET /v1/judge-templates` → `{data: [{key, version, name, description, needs, kind, threshold,
  languages, calibrationSize: {en, id}}], nextCursor: null}` for any authenticated principal (not tenant data),
  `GET /v1/judge-templates/{key}?version=` → the full template with its calibration examples;
  an unknown key or version is `404 not_found`. `POST …/judges/{judgeId}/templates`
  `{template, version?, languages?}` copies the template's calibration examples into the judge's items and
  enqueues `judge_calibrate` → `202 {jobId, added}`; installing the same template, version and language again
  adds nothing (`added: 0`) but still enqueues. An unknown template, version or language is `400 invalid_request`
  at `/template`, `/version` or `/languages/<n>`.
- Annotation: `GET/POST …/annotation-queues`, `GET …/annotation-queues/{id}/next` (claims the next pending item),
  `POST …/annotation-items/{id}/labels` `{values, comment}`, `POST …/annotation-items/{id}/skip`. A label is checked
  against the queue's rubric: every rubric key is required, `binary` takes `true`/`false`, `scale` a number in the
  question's `min`–`max` (1–5 when it names neither), `categorical` one of its `options`, and a key the rubric does
  not define is `400 invalid_request`. A label from a reviewer whose claim expired or was taken is
  `409 annotation_claimed`, and the item stays open.
- Monitors: `GET/POST …/slos`, `PATCH/DELETE …/slos/{id}`, `GET …/alerts`, `GET/POST …/webhooks`, `DELETE …/webhooks/{id}`,
  `POST …/webhooks/{id}/test`.
  SLO body `{name, targetId?, indicator, comparator: "gte"|"lte", objective, windowMinutes, isEnabled}`. Indicators, computed
  over production traces of the window: `error_rate`, `negative_feedback_rate`, `latency_p95_ms`, `cost_per_trace_micro_usd`,
  `online_pass_rate` / `online_metric:<metric>`: production scores only — every `online_evaluator_id` score, both
  trace-level and session-level, plus every `source = 'code'` score with a `trace_id` (production code posts scores
  through `POST …/scores`, source `code`). `online_pass_rate` therefore mixes trace and session rows. Offline eval-run
  trial scores are never counted, nor are human, rule or feedback scores and unjudged/run-anchored `code` scores.
  `online_pass_rate` is the share of those scores that passed;
  `online_metric:<metric>` is the mean of one production score named `<metric>` where `<metric>` matches
  `^[a-z0-9][a-z0-9_.:-]{0,63}$`. `PATCH …/slos/{id}` keeps the target when `targetId` is absent and
  clears it with `"targetId": null`. `cost_per_trace_micro_usd` is the mean over the priced traces only; when the window
  holds a trace whose model has no price row, the SLO's `lastValue` and the alert's `value` are a lower bound and
  `isValuePartial` is `true`.
  A window with no data sets the SLO's state to `no_data` and does not resolve a firing alert; only `ok` resolves one.
  `GET …/alerts` (`state`) paged, newest first, each `{id, sloId, state, value, isValuePartial, firedAt, resolvedAt,
  slo: {id, name}}`. Webhook body `{url, eventTypes, isEnabled}`;
  `POST …/webhooks` returns `201 {webhook, secret}` (signing secret shown once).
  A webhook `url` must be https (`http://` only with `HYPERION_ALLOW_INSECURE_WEBHOOKS=true`) and public: loopback,
  private, link-local, CGNAT, unique-local, multicast, unspecified and cloud metadata addresses, and the names
  `localhost`, `*.localhost`, `*.local`, `*.internal` and `metadata.google.internal`, are `400 invalid_request`
  unless `HYPERION_ALLOW_PRIVATE_NETWORKS=true`. A judge's `config.baseUrl` takes the same rule on create and update.
  The worker resolves a webhook's host again at delivery, so a name that rebinds to one of those addresses after this
  check is still refused.
- Alert channels: `GET/POST …/alert-channels`, `GET/PATCH/DELETE …/alert-channels/{id}`,
  `POST …/alert-channels/{id}/test`. Body `{kind: "slack"|"pagerduty", name, url?, routingKey?, region?, eventTypes,
  isEnabled}`. A `slack` channel takes `url`, an incoming-webhook URL whose origin is one of
  `HYPERION_SLACK_WEBHOOK_BASE_URLS`; a `pagerduty` channel takes `routingKey` (32 characters) and `region: "us"|"eu"`
  (default `us`). The URL and the routing key are secrets: encrypted at rest, never returned, and a read shows only
  `hint` (the host and last four characters of a Slack URL, or the last four of a key). A read returns
  `{id, projectId, kind, name, hint, region, eventTypes, isEnabled, lastDeliveryAt, lastDeliveryStatus,
  lastDeliveryError, createdAt, updatedAt}`. `PATCH` keeps the stored destination when `url`/`routingKey` is absent and rotates it when the
  field is sent; the kind never changes. An admin creates, changes, deletes or tests; a member reads. Every change is
  audited. PagerDuty is offered `slo.breached`, `slo.recovered`, `run.regressed` and `redteam.finding_found` only, so any
  other event is `400 invalid_request` at `/eventTypes/<n>`; Slack takes all six webhook events. A response is `201` with
  the channel, never with the destination. `POST …/{id}/test` sends one message synchronously → `200 {isAccepted,
  statusCode}`; a provider that refuses is `isAccepted: false` with its status. A call that does not complete is
  `504 timeout`, or `403 permission_denied` when the egress rule refuses the address. A PagerDuty test that is accepted
  is followed by a `resolve` with the same `hyperion-test-{channelId}` key, so a test leaves no open incident. Delivery
  picks the event up in the same transaction that emits it: one `alert_delivery` job per
  enabled subscribed channel, retried with back-off — a 429's `Retry-After` becomes the next attempt's delay, a 5xx is
  retried, any other 4xx stops — and the outcome is on the channel (`lastDeliveryStatus` `succeeded`/`failed`,
  `lastDeliveryError` fixed text, never the provider's body). A breached SLO triggers a PagerDuty incident keyed
  `hyperion-slo-alert-{alertId}` and its recovery resolves the same key; `run.regressed` keys on the run and
  `redteam.finding_found` on the scan, at severity `high` or `critical` only. The Slack button opens the run, scan or
  trace the event names; feedback without a trace opens the review queue.
- Shapes: DatasetItem `{id, input, expected, context, metadata, sourceTraceId, createdAt}`; `GET …/datasets/{id}` returns
  Dataset with `items` (first 500) and `nextCursor` (`?cursor=` for the next 500). PromptVersion `{id, version, template, variables, model, params, note, createdAt}`;
  `GET …/prompts/{key}` returns Prompt with `versions` newest first and `labels: {name: version}`. AnnotationItem
  `{id, queueId, traceId, trialId, input, output, expected, reason, createdAt}`; `…/next` returns `204` when the queue is empty.
  Judge body `{key, name, provider: "openai"|"anthropic", model, config: {apiKeySecret?, baseUrl?, temperature?}, isDefault}`.
- Playground: `POST …/playground/run` `{targetId | targetConfig, messages, vars}` → `200 TargetOutput` (not stored),
  `POST …/traces/{traceId}/replay` `{targetVersionId}` → `200 TargetOutput`. A stored `targetId` needs `write`; an
  ad-hoc `targetConfig` needs `admin` (`403 permission_denied`), because it can point the project's secrets at any
  address. A config that carries a secret value instead of a `{{ secrets.NAME }}` reference is `400 invalid_request`,
  and only the secrets the config references are decrypted. Each project may make 60 calls a minute across both routes
  (`429 rate_limited` with `Retry-After`). The adapter gives up after 25 s, inside the server's 30 s request bound, and
  answers `504 timeout`. Every call writes an audit event with the actor, the target (`targetId` or `ad hoc`) and the
  URL's host, never the request or the answer.

## Provisioning (host platforms)

- `PUT /v1/provisioning/orgs/{externalId}` `{name, slug?}` → `200|201 Org` (org-level admin key of the host's
  instance-admin org, or instance admin session).
- `PUT /v1/provisioning/orgs/{externalId}/projects/{projectExternalId}` `{name}` → `200|201 Project`.

## Embedding

Host pages load `GET /embed/hyperion.js` (one ES module, served by the server with
`Cache-Control: public, max-age=300` and an `ETag`) and render custom elements with an embed token:

| Element | Attributes | Needs view / permission | Reads |
|---|---|---|---|
| `<hyperion-agent-quality>` | `agent` (id or key; defaults to the token's `target`), `suite` (key), `limit` (default 12) | `agent_quality` | `GET …/targets/{id}`, `…/targets/{id}/quality` |
| `<hyperion-run-diff>` | `run` | `run_diff` | `GET …/runs/{runId}` |
| `<hyperion-trace>` | `trace` (trace id) | `trace` | `GET …/traces/{traceId}` |
| `<hyperion-feedback>` | `trace` | `feedback` permission | `POST …/feedback` |

The end-user routes `GET …/users` and `…/users/{externalUserId}` also serve the `trace` view, filtered to the token's
`target`.

Every element also takes `token`, `base-url` (defaults to the script's origin) and `locale` (`en` or `id`;
defaults to the nearest `lang` attribute, then the browser). The project comes from the token. Set the
`tokenProvider` property to an async function returning a fresh token and the elements refresh before
expiry and once on a `401`; without it they fire `hyperion-token-expired` (bubbles, composed) and the host
sets a new `token`. `<hyperion-agent-quality>` fires `hyperion-open-run` `{runId}`; `<hyperion-feedback>`
fires `hyperion-feedback-sent` `{value}`. Colours come from `--hyperion-ink`, `--hyperion-ink-muted`,
`--hyperion-line`, `--hyperion-surface`, `--hyperion-surface-sunken`, `--hyperion-accent`, `--hyperion-good`,
`--hyperion-bad`, `--hyperion-radius`, `--hyperion-font-size`, `--hyperion-font-data`.

Server rules for embed-token requests:

- EmbedKey: `{id, orgId, name, allowedOrigins: string[], revokedAt, createdAt}`; each origin is
  `scheme://host[:port]` with no path, and an empty list allows any site.
- Cross-origin: `OPTIONS` on `/v1/projects/*` answers any origin with `Access-Control-Allow-Origin: <origin>`,
  `Access-Control-Allow-Headers: Authorization, Content-Type`, `Access-Control-Allow-Methods: GET, POST`,
  `Vary: Origin`, and never `Allow-Credentials` (embed requests carry no cookie). When the embed key has
  `allowedOrigins` (`POST …/embed-keys` `{name, allowedOrigins?: string[]}`), a request whose `Origin` is not
  listed, is `null`, or is missing is `403 permission_denied`. An `iat` more than 30 s in the future is refused.
- A route is allowed only if it is in the table above and the token's `views` include its view, and its
  method is covered by `permissions` (`read` for GET; `feedback` for `POST …/feedback`; `write_cases` for
  `POST …/traces/{traceId}/cases`). A route that is not in the table serves no embed view, so an embed
  token gets `403 permission_denied` on it; every dataset, prompt, judge, annotation, SLO, alert,
  webhook and alert-channel route under `/v1/projects/{p}` is one of those.
- Feedback posted with an embed token takes `externalUserId` from the token's `sub`; a body value is ignored.

## Overview

- `GET /v1/projects/{p}/overview` → `{targets: [{target, latestVersion, latestRun: Run|null, previousRun: Run|null,
  passRateDelta: number|null, openAlerts: number}], recentRuns: Run[], tracesLast24h: number,
  feedbackNegativeLast24h: number, costMicroUsdLast24h: number}`.

## Webhook events

`run.completed`, `run.regressed`, `slo.breached`, `slo.recovered`, `redteam.finding_found`, `feedback.received`,
body `{id, type, occurredAt, tenantId, data}` with `X-Hyperion-Signature: t=<unix>,v1=<hex HMAC-SHA256 of "t.body">`.
`run.completed` is sent for every terminal run — `succeeded`, `failed` or `cancelled` — with `data.status`.
One delivery attempt per retry carries the event's original `occurredAt`; it is fixed when the event is emitted.
`redteam.finding_found` carries the most severe finding's `data.severity` and `data.plugin` beside
`data.findings`. An alert channel subscribes to the same events through the same emit path.

## SDKs

- TypeScript: `packages/sdk` (`@hyperion/sdk`, `bun test src`).
- Python: `packages/python` (`hyperion-sdk`, import `hyperion`, `packages/python/check.sh`). Same surface in Python idiom: `Hyperion`/`AsyncHyperion`, `sign_embed_token`, `hyperion.otel`, `hyperion.testing`. See `packages/python/README.md`.

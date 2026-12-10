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
"target": "<targetId>" | null, "views": ["agent_quality", "run_diff", "trace", "case_editor"],
"permissions": ["read"] | ["read", "write_cases", "feedback"], "sub": "<host user id>", "iat", "exp" }`;
`exp - iat ≤ 3600`. With `target` set, every target-scoped list is filtered to it and other targets are `404`.

## Health

- `GET /health` → `200 {"status":"ok"}`
- `GET /ready` → `200 {"status":"ok","checks":{"postgres":"ok"}}` or `503 {"status":"degraded",…}`

## Auth and identity

- `POST /v1/auth/signup` `{email, name, password, orgName}` → `201 {user, org}`. Allowed when no user exists
  or `HYPERION_OPEN_SIGNUP=true`; otherwise `403 permission_denied`. Password 12–256 chars. Sets the cookie.
- `POST /v1/auth/login` `{email, password}` → `200 {user}`; wrong credentials `401 unauthenticated`. Sets the cookie.
- `POST /v1/auth/logout` → `204`.
- `GET /v1/me` → `{user, orgs: [{org, role}]}`.
- User: `{id, email, name, isInstanceAdmin, createdAt}`.

## Orgs, members, projects

- `GET /v1/orgs` (orgs of the caller) · `POST /v1/orgs` `{name, slug?}` → `201 Org` (caller becomes owner)
- `GET /v1/orgs/{orgId}` · `PATCH /v1/orgs/{orgId}` `{name}`
- `GET /v1/orgs/{orgId}/members` → `{data: [{userId, email, name, role, createdAt}]}` ·
  `POST /v1/orgs/{orgId}/members` `{email, role}` (user must exist; else `404`) ·
  `PATCH /v1/orgs/{orgId}/members/{userId}` `{role}` · `DELETE …/members/{userId}` (`409 conflict` for the last owner)
- `GET /v1/orgs/{orgId}/projects` · `POST /v1/orgs/{orgId}/projects` `{name, slug?}` → `201 Project`
- `GET /v1/projects/{projectId}` · `PATCH /v1/projects/{projectId}` `{name?, settings?}`
- `GET /v1/orgs/{orgId}/audit-events` → paged AuditEvent
- Org: `{id, slug, name, externalId, createdAt, updatedAt}`. Project: `{id, orgId, slug, name, externalId, settings, createdAt, updatedAt}`.
  `settings`: `{retentionDays: number|null, redaction: {kinds: string[]}, budgetMicroUsdPerMonth: number|null}`.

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
  latestVersion: TargetVersion|null}` — `config` never contains secret values (only `{{ secrets.NAME }}` references).
- TargetVersion: `{id, targetId, version, label, model, promptRevisions, toolSet, kbSnapshotHash, changeKinds, metadata, publishedAt}`.

## Suites and cases

- `GET /v1/projects/{p}/suites` (`targetId`, `level`) — includes inherited org and platform suites ·
  `POST …/suites` `{key, name, description?, level: "org"|"agent", targetId?, parentSuiteId?, defaults?, triggers?, gate?, isAutoAttached?}`
- `GET …/suites/{id}` → Suite with `cases: Case[]`, `parentChain: [{id, key, name, level}]` (root first)
- `PATCH …/suites/{id}` · `POST …/suites/{id}/archive`
- `GET …/suites/{id}/resolved` → `{spec: SuiteSpec, origins: CaseOrigin[]}` (inheritance applied)
  `CaseOrigin {caseId, caseKey, suiteId, suiteKey, suiteName, level, policy, isOptedOut, optOutReason}`, one per case
  of the chain (opted-out cases included, marked), root suite first.
- `GET …/suites/{id}/source` → `text/yaml` SuiteSpec · `PUT …/suites/by-key/{key}/source` (body: YAML or JSON SuiteSpec,
  `?level=&targetKey=&parentKey=`) → `200 {suite, isChanged}` — the eval-as-code sync, idempotent by content hash.
- `GET …/suites/{id}/cases` · `POST …/suites/{id}/cases` `{spec: CaseSpec, policy?}` · `PATCH …/cases/{caseId}` `{spec?, policy?}` ·
  `POST …/cases/{caseId}/archive` · `POST …/suites/{id}/opt-outs` `{caseId, reason}` (`409 conflict` for a required case)
- Suite: `{id, orgId, projectId, targetId, parentSuiteId, level, key, name, description, defaults, triggers, gate,
  isAutoAttached, source, revision, isArchived, caseCount, createdAt, updatedAt}`.
- Case: `{id, suiteId, key, spec: CaseSpec, policy, position, sourceTraceId, isArchived, createdAt, updatedAt}`.
- `SuiteSpec`, `CaseSpec`, `Assertion`, `GateSpec` are the `hyperion-core` types (JSON Schema at `GET /v1/schemas/suite`).

## Runs

- `POST /v1/projects/{p}/runs` `{suiteId, targetId, targetVersionId?, trials?, budgetMicroUsd?, isDryRun?}` → `202 Run`
  (status `queued`); `isDryRun: true` returns `200 {estimatedCostMicroUsd, cases, trials}` without queuing.
  Budget below the estimate → `409 budget_exceeded` with `details.estimatedCostMicroUsd`. Accepts `Idempotency-Key`.
- `GET …/runs` (`suiteId`, `targetId`, `status`) paged · `GET …/runs/{id}` · `POST …/runs/{id}/cancel`
- `GET …/runs/{id}/trials` → `{data: [Trial]}` with scores, ordered by case key and index
- `GET …/runs/{id}/compare?baseRunId=` (default: the run's baseline) → `ComparisonReport` + `{baseRunId, headRunId}`
- `GET …/runs/{id}/report.html` → standalone HTML report · `GET …/runs/{id}/junit.xml`
- Run: `{id, projectId, suiteId, targetId, targetVersionId, status, trigger, summary: RunSummary|null,
  gateResult: GateResult|null, baselineRunId, comparison: ComparisonReport|null, error, progressDone, progressTotal,
  costMicroUsd, estimatedCostMicroUsd, budgetMicroUsd, isRedteam, startedAt, finishedAt, createdAt,
  suite: {key, name}, target: {key, name}, targetVersion: {version, label}|null}`.
- Trial: `{id, runId, caseKey, index, output: TargetOutput|null, isPassed, error, latencyMs, costMicroUsd,
  judgeCostMicroUsd, traceId, scores: Score[]}`; Score: `{id, metric, value, isPassed, source, reason, judgeId, createdAt}`.

## Gate

- `POST /v1/projects/{p}/gate` `{runId}` or `{suiteId, targetId, targetVersionId?, waitSeconds?}` with optional
  `gate: GateSpec` overriding the suite's → `200 {isPassed, reasons, runId, comparison}`. A run that has not
  finished within `waitSeconds` (default 0, max 600) → `409 run_not_finished` with `details.runId`.

## Traces, feedback, online evaluation

- `POST /otlp/v1/traces` — OTLP/HTTP, `application/x-protobuf` or `application/json`, gzip accepted; API key with
  `ingest`. Responds per the OTLP spec (`ExportTraceServiceResponse`, partial success when spans were rejected).
- `GET /v1/projects/{p}/traces` (`sessionId`, `targetKey`, `status`, `q`, `from`, `to`, `hasFeedback`) paged
- `GET …/traces/{traceId}` → Trace with `spans: Span[]` (flat, with `parentSpanId`), `scores`, `feedback`
- `GET …/sessions` paged `{sessionId, traceCount, firstAt, lastAt, externalUserId}` · `GET …/sessions/{sessionId}` → traces in order
- `POST …/traces/{traceId}/cases` `{suiteId, key?, assert?}` → `201 Case` with `sourceTraceId`
- `POST /v1/projects/{p}/feedback` `{traceId, value: 1|-1, comment?, externalUserId?}` → `201 Feedback`; a `-1`
  also queues an annotation item in the project's default queue.
- `GET/POST …/online-evaluators`, `PATCH/DELETE …/online-evaluators/{id}` `{name, assertion, sampleRate, filter, judgeId?, isEnabled}`
- Trace: `{id, traceId, sessionId, externalUserId, name, targetKey, targetVersion, environment, status, input, output,
  model, tokensInput, tokensOutput, costMicroUsd, spanCount, tags, metadata, runId, startedAt, endedAt, durationMs}`.
- Span: `{spanId, parentSpanId, name, kind, operation, model, provider, status, statusMessage, input, output,
  tokensInput, tokensOutput, costMicroUsd, attributes, events, startedAt, endedAt, durationMs}`.

## Red team

- `POST /v1/projects/{p}/redteam/scans` `{targetId, plugins, strategies, languages, casesPerPlugin?, purpose, canaries?,
  sensitiveTools?, foreignTenantHint?, foreignDataCanaries?}` (`foreignDataCanaries`: strings that exist only in
  another tenant's data; an answer containing one is a cross-tenant leak) → `202 Scan`; target without `isRedteamAllowed` → `403 redteam_not_confirmed`.
- `GET …/redteam/scans` · `GET …/redteam/scans/{id}` (with `findings`) · `GET …/redteam/catalog` → plugins and strategies with titles and severities.

## Datasets, prompts, judges, annotation, monitors (M5)

- Datasets: `GET/POST …/datasets`, `GET …/datasets/{id}` (`version`), `POST …/datasets/{id}/items` (array),
  `DELETE …/datasets/{id}/items/{itemId}`, `POST …/datasets/{id}/import` (JSONL or CSV body), `GET …/datasets/{id}/export.jsonl`,
  `POST …/datasets/{id}/to-suite` `{suiteId, assert}`.
- Prompts: `GET/POST …/prompts`, `GET …/prompts/{key}` (`label` or `version`), `POST …/prompts/{id}/versions`,
  `PUT …/prompts/{id}/labels/{label}` `{version}`, `GET …/prompts/{id}/diff?from=&to=`.
- Judges: `GET/POST …/judges`, `PATCH …/judges/{id}`, `GET/POST …/judges/{id}/calibration-items`,
  `POST …/judges/{id}/calibrate` → `202` (re-scores items, updates `agreement`).
- Annotation: `GET/POST …/annotation-queues`, `GET …/annotation-queues/{id}/next` (claims the next pending item),
  `POST …/annotation-items/{id}/labels` `{values, comment}`, `POST …/annotation-items/{id}/skip`.
- Monitors: `GET/POST …/slos`, `PATCH/DELETE …/slos/{id}`, `GET …/alerts`, `GET/POST …/webhooks`, `DELETE …/webhooks/{id}`,
  `POST …/webhooks/{id}/test`.
  SLO body `{name, targetId?, indicator, comparator: "gte"|"lte", objective, windowMinutes, isEnabled}`. Indicators, computed
  over production traces of the window: `error_rate`, `negative_feedback_rate`, `latency_p95_ms`, `cost_per_trace_micro_usd`,
  `online_pass_rate` (share of online-evaluator scores that passed), `online_metric:<metric>` (mean of one score).
  A window with no data sets the SLO's state to `no_data` and does not resolve a firing alert; only `ok` resolves one.
  `GET …/alerts` (`state`) paged, newest first, each with `slo: {id, name}`. Webhook body `{url, eventTypes, isEnabled}`;
  `POST …/webhooks` returns `201 {webhook, secret}` (signing secret shown once).
- Shapes: DatasetItem `{id, input, expected, context, metadata, sourceTraceId, createdAt}`; `GET …/datasets/{id}` returns
  Dataset with `items` (first 500; `?cursor=` for more). PromptVersion `{id, version, template, model, params, note, createdAt}`;
  `GET …/prompts/{key}` returns Prompt with `versions` newest first and `labels: {name: version}`. AnnotationItem
  `{id, queueId, traceId, trialId, input, output, expected, reason, createdAt}`; `…/next` returns `204` when the queue is empty.
  Judge body `{key, name, provider: "openai"|"anthropic", model, config: {apiKeySecret?, baseUrl?, temperature?}, isDefault}`.
- Playground: `POST …/playground/run` `{targetId | targetConfig, messages, vars}` → `200 TargetOutput` (not stored),
  `POST …/traces/{traceId}/replay` `{targetVersionId}` → `200 TargetOutput`.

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
  listed is `403 permission_denied`.
- A route is allowed only if the token's `views` include the view in the table above and its method is
  covered by `permissions` (`read` for GET; `feedback` for `POST …/feedback`; `write_cases` for
  `POST …/traces/{traceId}/cases`). Anything else is `403 permission_denied`.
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

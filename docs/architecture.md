# Hyperion architecture

Hyperion is a self-hostable platform to trace, evaluate, red-team and monitor AI agents, from one
test case up to every agent version in a multi-tenant product, and embeddable inside that product.
This file records the decisions. `docs/roadmap.md` records the order of work and its status.

## Decisions

| Question | Decision | Why |
|---|---|---|
| Name | Hyperion (was "Kaji" in the ideation doc) | Owner's choice. `hyperion.*` OTel attributes, `hyp_` key prefix. |
| License | Apache-2.0 for everything in this repository | Maximum adoption; a patent grant. A later `ee/` folder is possible without relicensing the core. |
| Backend language | Rust for the server, workers, CLI and ingest; TypeScript for the web app, the embed components and the TS SDK | One static binary is cheap to self-host and matches RantAI Agents. |
| Binary | One binary, `hyperion`, with subcommands `serve`, `worker`, `migrate`, `eval`, `gate`, `import` | `docker compose up` needs one image. |
| Metadata store | Postgres 16+, row-level security on every tenant table | Isolation enforced in the database, not only in handlers. |
| Trace store | Postgres behind a `TraceStore` trait first ("small mode" is the default); ClickHouse adapter later | Ship the loop first; the trait keeps the ClickHouse path open without a second code path in handlers. |
| Queue | Postgres `jobs` table with `FOR UPDATE SKIP LOCKED` | No Kafka or Redis dependency. |
| Object store | Not in v0. Large payloads are truncated at ingest: 64 KiB per message text and 8 KiB per attribute (`hyperion-ingest` `Limits`). S3 later. | Fewer moving parts. |
| Web | React 19 + Vite + TanStack Router + TanStack Query, plain CSS with design tokens | Fast, typed routing; tokens are shared with the embed components. |
| Embed | Framework-agnostic custom elements (Lit), themed with CSS custom properties, fed by the same REST API | Works inside any host design system. |
| Judges | Any OpenAI-compatible or Anthropic endpoint, configured per project; responses cached by content hash | No lock-in; self-hosters can point at a local model. |
| Suite format | YAML (`hyperion.yaml` / `*.suite.yaml`), JSON Schema published; importers for promptfoo and DeepEval | Eval-as-code and UI edit the same entity. |

## Crates and packages

```
rust/crates/
  hyperion-core       pure domain: suite schema, assertions, rule metrics, stats, comparison, redteam
                      generators. No I/O. Everything depends on it; it depends on nothing in the repo.
  hyperion-providers  adapters with network I/O: targets (HTTP template, OpenAI-compatible, Anthropic),
                      judges, the response cache trait. Depends on core.
  hyperion-eval       the runner: expands suite x target version x trials, calls targets and judges,
                      scores, enforces budgets, reports progress through a sink trait. Depends on
                      core and providers. Used by the CLI (local mode) and the worker.
  hyperion-db         Postgres: migrations, repositories, RLS session, job queue. Depends on core.
  hyperion-api        axum HTTP server: REST /v1, OTLP/HTTP ingest, auth, embed tokens, static web.
                      Depends on core, db, eval (for gate/compare logic only through core).
  hyperion-mcp        the MCP server: the twenty tools of docs/mcp.md, each a call through a
                      backend trait into the REST API, so no rule is copied. Imports no other
                      workspace crate; hyperion-cli composes the transports.
  hyperion-worker     job loop: eval runs, online evals, webhooks, alert evaluation, retention.
                      Depends on core, db, eval, providers.
  hyperion-cli        the `hyperion` binary: composition root for all of the above.
web/                  the full UI (TypeScript)
packages/embed        <hyperion-*> custom elements
packages/sdk          TypeScript client + OpenTelemetry helpers
sdks/python           Python client + OTel helpers (later)
migrations/           forward-only SQL, applied by `hyperion migrate`
```

Dependency direction is enforced by a test in `hyperion-cli` that reads `cargo metadata`: core
imports no other workspace crate; db and providers import only core; api and worker never import
each other.

## Tenancy

- `orgs` is the tenant. Every tenant-owned table has `org_id` (the `tenant_id` of the conventions)
  and, below the org level, `project_id`.
- The application connects as the role `hyperion_app`, which has no `BYPASSRLS`. Each request runs
  in a transaction that first calls `select set_config('hyperion.org_id', $1, true)`. Every policy is
  `org_id = current_setting('hyperion.org_id', true)::uuid`. With no setting, a query sees nothing.
- Migrations run as the owner role. Cross-tenant lookups that must happen before the tenant is known
  (API key lookup, session lookup, embed key lookup) go through `security definer` functions that
  return only the minimum (`org_id`, `project_id`, scopes).
- Every route has a cross-tenant test with an owner positive control: org A's credential reads its
  own resource (200) and gets `404 not_found` for org B's id.

## Auth

| Caller | Credential | Scope |
|---|---|---|
| Person in the web app | `hyperion_session` cookie (HttpOnly, SameSite=Lax), opaque token, hashed in `sessions` | Orgs they are a member of; role `owner`, `admin`, `member`, `viewer` |
| Program, CI, SDK, OTel exporter | `Authorization: Bearer hyp_sk_…` API key, hashed with SHA-256, shown once | One project; scopes `ingest`, `read`, `write`, `admin` |
| Host product embedding views | `Authorization: Bearer <JWT>` HS256, signed with an embed key secret the host holds | `{org, project, target?, views[], permissions[]}`, `exp` at most 1 hour after `iat` |
| Host provisioning tenants | Org-level API key with `admin` scope | `PUT /v1/provisioning/orgs/{externalId}` |

Passwords are hashed with Argon2id. OIDC sign-in is planned (M6).

## Data flow

1. **Offline eval.** `hyperion eval run` (local) or `POST /v1/projects/{id}/runs` (server) creates a
   run. The worker claims the job, resolves the effective suite (inheritance), calls the target for
   each case x trial, scores with rule metrics first and judges second, writes `trials` and
   `scores`, and finishes with a summary (pass rate with a Wilson 95% interval, cost, latency). It
   then compares with the previous run of the same suite on the previous target version and emits
   `run.completed` and, if needed, `run.regressed`.
2. **Gate.** `POST /v1/projects/{id}/gate` or `hyperion gate` evaluates thresholds against a finished
   run (or waits for one) and returns `{ isPassed, reasons[] }`. The CLI exits 1 on fail.
3. **Publish trigger.** The host calls `POST /v1/projects/{id}/targets/{targetId}/versions` with what
   changed. Hyperion records the version and enqueues runs of every suite attached to the target
   (including inherited ones) whose trigger list includes `publish`.
4. **Traces.** OTLP/HTTP (protobuf or JSON) at `POST /otlp/v1/traces` with a project API key. Spans
   are normalised from `gen_ai.*` and `hyperion.*` attributes into `traces`/`spans` rows (tokens, cost,
   model, input, output). PII redaction runs before the write.
5. **Production loop.** A trace (or a thumbs-down feedback on it) becomes a case with
   `POST …/traces/{traceId}/cases`, keeping `source_trace_id`. Online evaluators score a sampled share
   of new traces with the same metric definitions as offline runs.

## Metric model

A metric is identified by `type` and configured per assertion. Rule metrics are pure functions in
core and are always run before judges; a case's judges are skipped when `skipJudgesOnRuleFailure`
is set. Every score is `0.0..=1.0` with a `isPassed` decided by the assertion's `threshold`
(default 1.0 for rules, 0.5 for judges). Judge metrics (G-Eval rubric, faithfulness, answer
relevancy, context precision/recall, tool correctness, task completion, role adherence, toxicity,
bias) are prompt templates in `hyperion-providers/src/judge/prompts.rs` and are executed by
the judge adapter in providers.

## Error codes

`.agents/error-codes.tsv` is the registry; `scripts/error-codes.sh --write` generates
`rust/crates/hyperion-api/src/error_codes.rs` and `web/src/lib/error-codes.ts`.

# Hyperion roadmap

Each milestone ends in one proof. Slices inside a milestone touch different paths and run in
parallel. Status is updated by the lead when a slice merges to `main`.

| Milestone | Scope | Proof |
|---|---|---|
| **M0 Foundation** | Guidelines, gate, workspace, core contract types, full SQL schema with RLS, error registry, compose | `scripts/check.sh` prints `check: PASS` |
| **M1 Eval core** | Rule metrics, stats, comparison, targets (HTTP, OpenAI-compatible, Anthropic), judges, cache, runner, `hyperion eval`/`gate` locally, JSON + JUnit + HTML reports, promptfoo import | `hyperion eval run examples/support-bot.suite.yaml` runs against a mock target and `hyperion gate` exits 1 on a seeded regression |
| **M2 Server** | Repositories + RLS + job queue, auth (sessions, API keys), orgs/projects/members, targets + versions, suites + cases + inheritance, runs + compare + gate API, worker, publish trigger, webhooks | Publishing a target version produces a run and a diff, visible in the web app |
| **M3 Observe** | OTLP/HTTP ingest (protobuf + JSON), GenAI semconv normalisation, cost table, traces/sessions API, trace → case, feedback ingest, online evaluators, PII redaction | A thumbs-down posted for a trace becomes a case in under a minute |
| **M4 Red team + Embed** | Attack plugins x strategies, EN + ID corpora, scan runs, findings; embed keys, JWT scope enforcement, `<hyperion-*>` components, provisioning API | A host page shows per-agent quality with one script tag and a token |
| **M5 Depth** | Datasets (versioned, CSV/JSONL import/export), prompts + versions + labels, judge calibration + agreement, annotation queues, SLOs + alerts, playground + trace replay, audit log, encrypted secrets | Judge–human agreement shown per judge |
| **M6 Later** | ClickHouse trace store | — |

## Slices

Workers: DeepSeek V4.1 Flash and Muse Ember on `thinkstation` and `bluefin` for Rust; the lead
writes the web UI. Every worker branch is gated (`scripts/guard-diff.sh`, `scripts/check.sh`),
reviewed, merged into `main` by the lead and pushed.

| Id | Slice | Paths | Status |
|---|---|---|---|
| M0 | Foundation and contracts | everything | done |
| M1-a | Core: rule metrics, stats, comparison, gate evaluation | `rust/crates/hyperion-core/` | done |
| M1-b | Providers: targets, judges, cache | `rust/crates/hyperion-providers/` | done |
| M1-c | Runner + CLI local mode + reports + promptfoo import | `rust/crates/hyperion-eval/`, `rust/crates/hyperion-cli/` | done |
| M2-a | DB: repositories, RLS session, queue | `rust/crates/hyperion-db/` | done |
| M2-b | API: auth, orgs, projects, keys, targets, suites, runs, gate | `rust/crates/hyperion-api/` | done |
| M2-c | Worker: run jobs, publish trigger, webhooks | `rust/crates/hyperion-worker/` | done |
| M2-ui | Web: shell, auth, overview, targets, suites, runs, compare | `web/` | done |
| M3-a | OTLP ingest + normalisation + cost | `rust/crates/hyperion-ingest/` | done |
| M3-b | Traces API, trace → case, feedback, online evaluators | api + worker | done |
| M3-ui | Traces, sessions, trace waterfall, feedback | `web/` | done |
| M4-a | Red team generators + scans | `hyperion-core/src/redteam/`, api, worker | done |
| M4-b | Embed keys, JWT, provisioning | api | done |
| M4-ui | `packages/embed` components, red-team screens | `packages/embed/`, `web/` | done |
| M5-* | Datasets, prompts, judges, annotation, alerts, audit, secrets | api, worker, web | done |
| M5-ui | Production scoring, playground, trace replay, audit log | `web/` | done |
| M6-a | One binary: `migrate`, `serve --with-worker`, `worker`, probes, shared key loader, container | `rust/crates/hyperion-cli/`, `hyperion-db/src/crypto.rs`, `Dockerfile`, `compose.yaml` | done |
| M6-b | Guard: runtime policies, prompt-injection rule (EN/ID), decision API, web page | core, db, api, sdk, `web/` | done |
| M6-c | API fixes from the web/API contract audit | api, worker, sdk | done |
| M6-d | Model prices: admin API, stored table everywhere, unknown cost shown as unknown, price editor | api, worker, `web/` | done |
| M7-a | Python SDK: sync and async client, embed tokens, OpenTelemetry setup | `packages/python/` | in progress |
| M7-b | API consistency: JSON Pointer field paths, unknown judge cost, gate with no gate, redaction kinds | api, worker, sdk | in progress |
| M7-c | OIDC sign-in per organisation: discovery, PKCE, JIT members, require-SSO, sign-in screens | api, db, `web/` | in progress |

## Later work

- Secrets: per-secret allowed hosts, so a secret can only be sent to the hosts its owner named.

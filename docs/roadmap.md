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
| **M6 Later** | ClickHouse trace store, OIDC SSO, Python SDK, runtime guard API, DeepEval import | — |

## Slices

Workers: DeepSeek V4.1 Flash and Muse Ember on `thinkstation` and `bluefin` for Rust; the lead
writes the web UI. Every worker branch is gated (`scripts/guard-diff.sh`, `scripts/check.sh`),
reviewed, merged into `main` by the lead and pushed.

| Id | Slice | Paths | Status |
|---|---|---|---|
| M0 | Foundation and contracts | everything | done |
<<<<<<< HEAD
| M1-a | Core: rule metrics, stats, comparison, gate evaluation | `rust/crates/hyperion-core/` | done |
| M1-b | Providers: targets, judges, cache | `rust/crates/hyperion-providers/` | done |
=======
| M1-a | Core: rule metrics, stats, comparison, gate evaluation | `rust/crates/hyperion-core/` | todo |
| M1-b | Providers: targets, judges, cache | `rust/crates/hyperion-providers/` | done |
>>>>>>> 7ca3105 (fix(providers): address review findings)
| M1-c | Runner + CLI local mode + reports + promptfoo import | `rust/crates/hyperion-eval/`, `rust/crates/hyperion-cli/` | todo |
| M2-a | DB: repositories, RLS session, queue | `rust/crates/hyperion-db/` | todo |
| M2-b | API: auth, orgs, projects, keys, targets, suites, runs, gate | `rust/crates/hyperion-api/` | todo |
| M2-c | Worker: run jobs, publish trigger, webhooks | `rust/crates/hyperion-worker/` | todo |
| M2-ui | Web: shell, auth, overview, targets, suites, runs, compare | `web/` | done |
| M3-a | OTLP ingest + normalisation + cost | `rust/crates/hyperion-api/src/otlp/`, `hyperion-core/src/genai/` | todo |
| M3-b | Traces API, trace → case, feedback, online evaluators | api + worker | todo |
| M3-ui | Traces, sessions, trace waterfall, feedback | `web/` | done |
| M4-a | Red team generators + scans | `hyperion-core/src/redteam/`, api, worker | core done; scans with M2-b/M2-c |
| M4-b | Embed keys, JWT, provisioning | api | todo |
| M4-ui | `packages/embed` components, red-team screens | `packages/embed/`, `web/` | done |
| M5-* | Datasets, prompts, judges, annotation, alerts, audit, secrets | api, worker, web | web done; api and worker todo |

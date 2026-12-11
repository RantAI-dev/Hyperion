# Hyperion roadmap

Each milestone ends in one proof. Slices inside a milestone touch different paths and run in
parallel. Status is updated by the lead when a slice merges to `main`.
M8 and M9 come from the comparison with six other tools in `docs/parity.md`.

| Milestone | Scope | Proof |
|---|---|---|
| **M0 Foundation** | Guidelines, gate, workspace, core contract types, full SQL schema with RLS, error registry, compose | `scripts/check.sh` prints `check: PASS` |
| **M1 Eval core** | Rule metrics, stats, comparison, targets (HTTP, OpenAI-compatible, Anthropic), judges, cache, runner, `hyperion eval`/`gate` locally, JSON + JUnit + HTML reports, promptfoo import | `hyperion eval run examples/support-bot.suite.yaml` runs against a mock target and `hyperion gate` exits 1 on a seeded regression |
| **M2 Server** | Repositories + RLS + job queue, auth (sessions, API keys), orgs/projects/members, targets + versions, suites + cases + inheritance, runs + compare + gate API, worker, publish trigger, webhooks | Publishing a target version produces a run and a diff, visible in the web app |
| **M3 Observe** | OTLP/HTTP ingest (protobuf + JSON), GenAI semconv normalisation, cost table, traces/sessions API, trace → case, feedback ingest, online evaluators, PII redaction | A thumbs-down posted for a trace becomes a case in under a minute |
| **M4 Red team + Embed** | Attack plugins x strategies, EN + ID corpora, scan runs, findings; embed keys, JWT scope enforcement, `<hyperion-*>` components, provisioning API | A host page shows per-agent quality with one script tag and a token |
| **M5 Depth** | Datasets (versioned, CSV/JSONL import/export), prompts + versions + labels, judge calibration + agreement, annotation queues, SLOs + alerts, playground + trace replay, audit log, encrypted secrets | Judge–human agreement shown per judge |
| **M8 Parity** | What all six tools in `docs/parity.md` have and Hyperion lacks: framework integrations, prompts delivered to the app, code scorers, simulated users and conversation scoring, a users page, a judge library in English and Indonesian, an MCP server | An OpenAI Agents SDK app traced by its stock instrumentor shows each conversation, its end user's cost and a session score; a suite with a simulated user and a code scorer fails CI on a seeded regression |
| **M9 Lead** | Where Hyperion can be ahead: adaptive red teaming with tool attacks and framework mapping, Malay checks and translated attacks for Thai, Vietnamese and Tagalog, Helm with a tested backup and upgrade, SCIM in open source, Slack and PagerDuty alerts, trace export | A Crescendo scan in Indonesian finds a cross-object leak in a tool-using agent and names its OWASP ids; a Helm install on kind is restored from the documented backup |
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
| M7-a | Python SDK: sync and async client, embed tokens, OpenTelemetry setup | `packages/python/` | done |
| M7-b | API consistency: JSON Pointer field paths, unknown judge cost, gate with no gate, redaction kinds | api, worker, sdk | done |
| M7-c | OIDC sign-in per organisation: discovery, PKCE, JIT members, require-SSO, sign-in screens | api, db, `web/` | done |
| M8-a | Integrations: read OpenInference message and tool attributes and the Vercel AI SDK's usage and tool calls; ingest tests from recorded exports of OpenAI Agents SDK, LangChain/LangGraph, LlamaIndex, Vercel AI SDK, Pydantic AI and CrewAI; one setup page each | `rust/crates/hyperion-ingest/`, `docs/integrations/`, `examples/integrations/` | done |
| M8-b | Prompt delivery: SDK fetch by label with cache and fallback (TS, Python), label history and rollback, prompt key and version on traces | `packages/sdk/`, `packages/python/`, db, api, ingest | done |
| M8-c | Code scorers: an `http` assertion calling the user's own scorer (egress rules apply), a `script` assertion run only by the CLI, a scores endpoint for scores computed in the user's code | core, providers, eval, cli, api | done |
| M8-d | Conversations: simulated-user cases (persona, goal, turn limit), conversation metrics, online evaluators over a whole session, users API | core, eval, worker, api, db | done |
| M8-e | Judge library: templates in English and Indonesian with calibration sets, added to a project in one step | core, providers, api | done |
| M8-f | MCP server: traces, runs, suites and prompts for coding agents, on project API keys (`rmcp`, approved by the owner 2026-12-11) | new crate, cli | done |
| M8-ui | Users page, prompt label history, judge gallery, simulated conversations in run results, integration setup | `web/` | done |
| M9-a | Adaptive red team: attacker-model strategies (iterative, Crescendo), tool and API plugins (cross-object access, SSRF, injection through tools and tool output), findings mapped to OWASP LLM, OWASP Agentic, NIST AI RMF and MITRE ATLAS | `hyperion-core/src/redteam/`, worker, api | done |
| M9-b | Malay corpus and guard rules, close enough to Indonesian for the team to check. Thai, Vietnamese and Tagalog attacks are translated at run time by the attacker model from M9-a and marked machine-translated in findings, because nobody on the team can check hand-written seeds in those languages | `hyperion-core/src/redteam/`, `hyperion-core/src/rules/` | done |
| M9-c | Helm chart with a kind smoke test, tested backup, restore and upgrade guide, scheduled trace export to S3-compatible storage | `deploy/`, worker, docs | done |
| M9-d | SCIM 2.0 users and groups, groups mapped to roles | api, db | done |
| M9-e | Alerts to Slack and PagerDuty | worker, api, `web/` | done |
| M9-ui | Tool-argument checks, framework map and setup checks on scans, translated languages and judge needs on a new scan, SCIM tokens and group roles, member states, alert channels, trace export settings | `web/` | done |
| M9-f | MCP reach: red-team scans and catalog, run trials and cancel, overview and alerts, judges, feedback and scores, target versions, replay and playground (14 tools, 34 in all); key, member, secret and delete actions stay out of reach on purpose | `rust/crates/hyperion-mcp/`, `docs/mcp.md` | done |

## Later work

- Secrets: per-secret allowed hosts, so a secret can only be sent to the hosts its owner named.

# Changelog

Each release lists what a user can do that they could not before. The format follows
[Keep a Changelog](https://keepachangelog.com/en/1.1.0/); versions follow
[Semantic Versioning](https://semver.org/). Before 1.0, a minor release may change the API.

## [Unreleased]

### Fixed

- The Python SDK's README and its missing-extra error told you to `pip install hyperion-sdk`. That
  name on PyPI is an unrelated project; both now give the install from this repository.

## [0.1.0] - 2026-12-11

The first release: one binary that runs the server, the worker and the CLI, the web app it serves,
and a container image.

### Install

```bash
# The whole platform, with its own Postgres (Docker):
curl -fsSL https://github.com/RantAI-dev/Hyperion/releases/download/v0.1.0/compose.yaml -o compose.yaml
docker compose up -d

# The binary only, for the CLI or a server on your own Postgres (Linux and macOS):
curl -fsSL https://github.com/RantAI-dev/Hyperion/releases/download/v0.1.0/install.sh | sh
```

Archives for Linux (x86_64, arm64; glibc 2.35 or newer) and macOS (Apple silicon, Intel), each
checked against `SHA256SUMS` by the install script. The image is
`ghcr.io/rantai-dev/hyperion:0.1.0` for `linux/amd64` and `linux/arm64`. The TypeScript and
Python SDKs are not on npm or PyPI yet; use them from `packages/` in the repository.

### Evaluate and gate

- Suites as YAML in your repository or edited in the web app, the same object either way, with
  inheritance from org and platform suites.
- Rule metrics before LLM judges, code scorers over HTTP or a local script, simulated users for
  multi-turn cases, and several trials per case with confidence intervals.
- `hyperion eval run` locally with JSON, JUnit and HTML reports; `hyperion gate` fails CI on a
  pass-rate floor, regressions, cost or latency.
- Publishing a target version runs the bound suites and compares the result with the version
  before it, case by case.
- Import from promptfoo and DeepEval test files.

### Observe

- OpenTelemetry ingest (OTLP over HTTP, protobuf and JSON) with the GenAI semantic conventions,
  OpenInference and the Vercel AI SDK; setup pages for the OpenAI Agents SDK, LangChain and
  LangGraph, LlamaIndex, Pydantic AI, CrewAI and the Vercel AI SDK.
- Traces, sessions, users, cost and latency; online evaluators on production traffic; feedback
  and scores from your own code; PII redaction.
- A bad trace or a thumbs-down becomes a test case in one step; annotation queues and judge
  calibration against human labels.
- SLOs with alerts to Slack, PagerDuty and webhooks; scheduled trace export to S3-compatible
  storage.

### Red team

- Attack plugins and strategies, including adaptive iterative and Crescendo attacks, tool and API
  attacks (cross-object access, SSRF, injection through tool output) and findings mapped to OWASP
  LLM Top 10, OWASP Agentic, NIST AI RMF and MITRE ATLAS.
- Hand-written attacks in English, Indonesian and Malay; Thai, Vietnamese and Tagalog attacks
  translated at run time and marked as machine-translated.
- Guard policies that check text before or after a model call.

### Prompts and datasets

- A prompt library with versions and labels, delivered to your application by the TypeScript and
  Python SDKs with a cache and a fallback.
- Versioned datasets with CSV and JSONL import and export; a playground and trace replay.

### Platform

- Multi-tenant organisations and projects with row-level security in Postgres; API keys with
  scopes; members, OIDC single sign-on and SCIM 2.0.
- Embed keys, signed tenant-scoped tokens and `<hyperion-*>` web components for host products;
  a provisioning API for platforms.
- An MCP server with 34 tools for coding agents, over streamable HTTP or stdio.
- A Helm chart with a tested backup, restore and upgrade path; an audit log.

[0.1.0]: https://github.com/RantAI-dev/Hyperion/releases/tag/v0.1.0

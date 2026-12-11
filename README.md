# Hyperion

**One self-hostable platform to trace, evaluate, red-team and monitor AI agents — from a single
test case up to every agent version in a multi-tenant product, and embeddable inside that product.**

Teams shipping agents stitch together a tracer, an eval runner, a red-team tool and a metrics
library, and still cannot answer "did version 7 of this agent get worse, and why?". Hyperion keeps
traces, test cases, runs, scores and red-team findings in one place, per agent version, with
tenant isolation enforced in the database so a platform can show each customer their own agents'
quality.

- **Evaluate**: suites as YAML in your repo or edited in the UI (the same object), rule metrics
  before LLM judges, multiple trials with confidence intervals, version-to-version regression.
- **Gate**: `hyperion gate` in CI, or the same check called by a host platform before "publish".
- **Observe**: OpenTelemetry (OTLP, GenAI semantic conventions) in; traces, sessions, cost, latency.
- **Close the loop**: a bad trace or a thumbs-down becomes a test case in one click.
- **Red team**: prompt injection, jailbreaks, PII leaks, excessive agency, in English and Indonesian.
- **Embed**: signed, tenant-scoped tokens and `<hyperion-*>` web components for host products.

Status: 0.1.0, the first release. What is in it: [CHANGELOG.md](CHANGELOG.md). What comes next:
[docs/roadmap.md](docs/roadmap.md).

## Install

**The whole platform**, with its own Postgres. Needs Docker:

```bash
curl -fsSL https://github.com/RantAI-dev/Hyperion/releases/latest/download/compose.yaml -o compose.yaml
docker compose up -d
```

Open <http://localhost:8080> and create the first account. The first user is the instance admin
and owns the first organisation. The port listens on this machine only; before serving others,
read the comments at the top of `compose.yaml`. `docker compose down -v` removes the database and
the generated encryption key.

**The binary**, for the CLI, the MCP server over stdio, or a server on a Postgres you already run.
Linux (x86_64, arm64) and macOS:

```bash
curl -fsSL https://github.com/RantAI-dev/Hyperion/releases/latest/download/install.sh | sh
```

It installs `hyperion` to `~/.local/bin` (`/usr/local/bin` as root) and the web app beside it,
after checking the download against the release's `SHA256SUMS`. Pin a version with
`sh -s -- --version 0.1.0`; choose the place with `--prefix`. Then, to run the server:

```bash
HYPERION_DATABASE_URL=postgres://user:password@localhost:5432/hyperion \
HYPERION_LISTEN=127.0.0.1:8080 HYPERION_COOKIE_SECURE=false \
hyperion serve --with-worker
```

Every variable is in [docs/configuration.md](docs/configuration.md); Kubernetes is in
[docs/deploy.md](docs/deploy.md).

**From a clone**, building everything from source: `docker compose up` at the repository root.

### Send traces

Point an OpenTelemetry exporter at the server. The endpoint is `POST /otlp/v1/traces` and the
credential is a project API key (`hyp_sk_…`, created in the web app):

```bash
export OTEL_EXPORTER_OTLP_ENDPOINT="http://localhost:8080/otlp"
export OTEL_EXPORTER_OTLP_PROTOCOL="http/protobuf"
export OTEL_EXPORTER_OTLP_HEADERS="Authorization=Bearer hyp_sk_replace_me"
```

### Gate CI

Run a suite against your agent and gate the report. The run writes JSON, JUnit and HTML; `--gate`
exits `1` when the pass-rate floor is missed, so CI needs no second command.

```bash
hyperion eval run examples/support-bot.suite.yaml --out report.json --html report.html \
  --gate --min-pass-rate 0.9
```

`hyperion gate report.json --min-pass-rate 0.9` re-checks a saved report offline, without running
anything.

Every command and flag is in [docs/cli.md](docs/cli.md).

Coding agents get the same reach through the MCP server: thirty-four tools over streamable HTTP
at `POST /v1/mcp` or over stdio under `hyperion mcp --url <base>`, so Claude Code, Cursor and
Codex can read traces, run evals and red-team scans, record feedback and change prompts. See
[docs/mcp.md](docs/mcp.md).

## Develop

See [AGENTS.md](AGENTS.md) for commands and [docs/architecture.md](docs/architecture.md) for the
design. The gate is `scripts/check.sh`.

## License

Apache-2.0. Telemetry: none. Hyperion sends nothing anywhere.

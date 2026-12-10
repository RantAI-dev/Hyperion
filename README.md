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

Status: under active development. See [docs/roadmap.md](docs/roadmap.md).

## Quick start

```bash
docker compose up
```

Open http://localhost:8080 and create the first account.

Run a suite locally, without a server:

```bash
hyperion eval run examples/support-bot.suite.yaml
hyperion gate report.json --min-pass-rate 0.9
hyperion import promptfoo promptfooconfig.yaml --out support.suite.yaml
```

Every command and flag is in [docs/cli.md](docs/cli.md).

## Develop

See [AGENTS.md](AGENTS.md) for commands and [docs/architecture.md](docs/architecture.md) for the
design. The gate is `scripts/check.sh`.

## License

Apache-2.0. Telemetry: none. Hyperion sends nothing anywhere.

# Command-line tools

The `hyperion` binary runs suites and gates locally, without a server, and runs the server itself.
Exit codes are the same for every command: `0` passed, `1` the gate failed or the health check
failed, `2` wrong usage or configuration, `3` the run could not finish or errored. Results go to
stdout, everything else (progress and warnings) to stderr.

## Server commands

`hyperion migrate`, `hyperion serve`, `hyperion worker` and `hyperion healthcheck` read
`docs/configuration.md`. They log one JSON object per line on stdout, filtered by `RUST_LOG`.
`hyperion mcp` is a client command and reads only `HYPERION_API_KEY`; see below.

### `hyperion migrate`

Connects with `HYPERION_DATABASE_URL` (or `DATABASE_URL`), applies the migrations in `migrations/`
in order, prints the schema version it reached and exits `0`. It creates `encryption.key` in
`HYPERION_DATA_DIR` when no key is configured, so a deployment can migrate before it starts the
server.

```bash
HYPERION_DATABASE_URL=postgres://hyperion:hyperion@localhost:5432/hyperion hyperion migrate
# schema version 6
```

### `hyperion serve [--with-worker]`

Migrates, binds `HYPERION_LISTEN` and serves the API. `--with-worker` also runs the job worker in
the same process: both halves share one SIGINT/SIGTERM, and if either fails the other stops
gracefully and the process exits non-zero. This is what the container runs.

```bash
HYPERION_DATABASE_URL=… hyperion serve --with-worker
```

### `hyperion worker`

Runs only the job loop, for a deployment that keeps the worker beside the server. It reads the
server's encryption key and refuses to start without one.

### `hyperion healthcheck`

`GET http://127.0.0.1:<port>/readyz` and exits `0` when it answers `200`, `1` when it does not. The
port is `--port`, or the port of `HYPERION_LISTEN`. The container's `HEALTHCHECK` runs it, so the
runtime image needs no curl.

```bash
hyperion healthcheck --port 8080
```

## `hyperion mcp --url <base>`

Serves the MCP tool table over standard input and output, calling the server at `--url` over
HTTP. The key comes from `HYPERION_API_KEY`, never from a flag, so it cannot land in shell history
or a process list. Standard output is the MCP stream, so logs go to stderr. The tool list, key
scopes and client wiring are in [docs/mcp.md](docs/mcp.md).

```bash
HYPERION_API_KEY=hyp_sk_... hyperion mcp --url http://localhost:8080
```

## `hyperion eval run <SUITE>...`

Runs one or more suite files. Each file is a run of its own.

```bash
hyperion eval run examples/support-bot.suite.yaml --trials 3 --concurrency 4 \
  --out report.json --junit junit.xml --html report.html
```

| Flag | What it does |
|---|---|
| `--trials N` | Trials per case, overriding the suite's default. |
| `--concurrency N` | Target calls in flight at once. |
| `--budget-usd USD` | Hard budget for one run, target and judges. |
| `--baseline REPORT` | Compare with a JSON report from an earlier run. |
| `--gate` | Evaluate the gate after the run and exit `1` when it fails. |
| `--min-pass-rate RATE` | Pass-rate floor for the gate; needs `--gate`. |
| `--max-regressions N` | Regressed-case limit for the gate; checked only with `--baseline`. |
| `--out FILE` | Write the JSON report. |
| `--junit FILE` | Write the JUnit XML report. |
| `--html FILE` | Write the standalone HTML report. |
| `--cache-dir DIR` | Where target and judge responses are cached. A cache hit costs `0` and keeps the recorded latency. |
| `--no-cache` | Never reuse a cached response. |
| `--filter GLOB` | Run only cases whose key matches. A required case it skips is named in a warning and is not checked by the gate. |
| `--allow-extends-outside` | Let `extends` reach a file outside the working directory. |
| `--strict-egress` | Block target and judge calls to loopback and private networks. |

### Budget

Before a trial starts, its cost is reserved against the budget: it starts only when the cost of
finished trials, the estimates of trials still in flight and its own estimate all fit. A trial that
already began is allowed to finish, so a run can overshoot by at most the in-flight trials that
cost more than they were estimated to. The estimate is the price table's figure for one trial of the
plan; when the target has no priceable model, the runner uses the largest trial cost it has seen,
and `0` before the first trial finishes, so the first trial always starts.

When the budget stops the queue the run writes `budget_exceeded` in the report and exits `3`.

### Simulated users

A case may carry `simulate: {persona, goal, maxTurns?, openingMessage?, language?}` instead of
`input`. The user is then played by the suite's `judge:` model configuration, and the conversation
runs until the simulated user ends it (`<<done>>` when the goal is met, `<<gave_up>>` when it
cannot be) or `maxTurns` target answers have happened. The trial's output is the target's last
answer and carries the whole transcript. Conversation metrics — `knowledge_retention`,
`conversation_completeness`, `turn_relevancy` — read the transcript; on a single-turn case they
are a suite validation error. See `examples/simulated-support.suite.yaml`.

### Extends

An `extends` path must resolve inside the current working directory. A suite committed to a
repository therefore cannot pull in a file from elsewhere on the machine; `--allow-extends-outside`
turns the check off. Absolute paths inside the working directory are fine.

### Code scorers

Two assertion kinds run user code instead of a rule or a judge. Both receive one JSON object
`{caseKey, input, output, expected, context, metadata, vars}` (`output` is the trial's recorded
output, text and tool calls included; `context` is the target's retrieved context, or the case's;
`vars` is the merged suite and case variables; `metadata` carries the case's `tags` and
`sourceTraceId`), and answer `{score, isPassed?, reason?}` with the
score in `0..1`. `isPassed` defaults to `score >= threshold` (default `0.5`). A non-2xx, a
timeout, a non-JSON or wrong-shaped answer, a score outside `0..1`, or an answer over 64 KiB fails
the assertion with an error reason naming which; it neither passes nor crashes the run.

- `http`: POST the trial to `url` (`timeoutMs` default 10000, 1000–30000). Header values may use
  `{{ secrets.NAME }}` references, resolved from the environment like target secrets. Runs wherever
  the server runs a suite.
- `script`: `command` is an argv array (non-empty), run without a shell with the trial JSON on
  stdin and the answer on stdout, in the suite file's directory and the user's environment
  (Unix only). On timeout the whole process group is killed; a non-zero exit fails the assertion
  with the first 2 KiB of its stderr in the reason (stderr also goes to the log). The server
  refuses a `script` assertion on every write path, and the worker refuses one at run time with a
  trial error.

`examples/scorers/` has one of each, Python standard library only, with a fake agent and a suite
to run them on.

## `hyperion gate <REPORT>`

Re-evaluates a JSON report against threshold flags, offline, and exits `1` when it fails.

```bash
hyperion gate report.json --min-pass-rate 0.9 --max-regressions 0
```

`--baseline` compares the report with another run; without it the gate uses the comparison saved in
the report.

## `hyperion import <promptfoo|deepeval> <FILE>`

Converts a promptfoo configuration (YAML or JSON) or a DeepEval dataset export (JSON) into a
Hyperion suite.

```bash
hyperion import promptfoo promptfooconfig.yaml --out support.suite.yaml
hyperion import deepeval dataset.json > support.suite.yaml
```

The suite YAML goes to stdout when `--out` is omitted. Every importer warning is printed on stderr
with its path, and a successful import still exits `0`; a parse or validation error exits `2`.

## `hyperion suite validate <FILE>...`

Parses, validates and resolves the `extends` chain of every suite file named. Prints one `ok` line
per file; any bad file exits `2`. `--allow-extends-outside` has the same meaning as for
`eval run`.

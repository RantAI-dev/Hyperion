# Command-line tools

The `hyperion` binary runs suites and gates locally, without a server. Exit codes are the same for
every command: `0` passed, `1` the gate failed, `2` wrong usage or configuration, `3` the run could
not finish or errored. Results go to stdout, everything else (progress and warnings) to stderr.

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

### Extends

An `extends` path must resolve inside the current working directory. A suite committed to a
repository therefore cannot pull in a file from elsewhere on the machine; `--allow-extends-outside`
turns the check off. Absolute paths inside the working directory are fine.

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

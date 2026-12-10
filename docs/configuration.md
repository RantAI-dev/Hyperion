# Configuration

Every variable Hyperion reads, parsed once at startup. A missing required variable, or one that
does not parse, stops the process with a message that names it and never echoes its value. Names are
`SCREAMING_SNAKE_CASE`, units are in the name, and booleans are `true` or `false`. `.env.example`
holds the same list with a short comment.

## Shared

| Variable | Default | Meaning |
|---|---|---|
| `HYPERION_DATABASE_URL` | required (falls back to `DATABASE_URL`) | Postgres URL; the server and worker connect with it. |
| `HYPERION_ENCRYPTION_KEY` | see below | 64 hex characters or base64 of 32 bytes. Encrypts secrets, embed keys and webhook secrets. Without it, `HYPERION_DATA_DIR/encryption.key` is read; without either, a handler that needs a secret fails with `internal` and the cause is logged. |
| `HYPERION_DATA_DIR` | `./.hyperion` | Where generated local state (the encryption key, the response cache) lives. |
| `HYPERION_PUBLIC_URL` | none | Public base URL, used in links. |
| `PORT` | `8080` | Server listen port. |
| `LOG_LEVEL` | `info` | `error`, `warn`, `info` or `debug`. |
| `HYPERION_MAX_BODY_BYTES` | `10485760` | Largest accepted request body, and the cap on a streamed upstream body. |
| `HYPERION_MAX_PAYLOAD_BYTES` | `65536` | Longest stored input or output text per trace or span. |
| `HYPERION_WORKER_CONCURRENCY` | `4` | Jobs one worker process runs at once. |
| `HYPERION_OPEN_SIGNUP` | `false` | Whether anyone may create an account. |

## Worker

| Variable | Default | Meaning |
|---|---|---|
| `HYPERION_WORKER_ID` | `<hostname>-<pid>` | The lease name stored on a claimed job. Two processes must not share one. |
| `HYPERION_WORKER_CONCURRENCY` | `4` | Handlers in flight at once (1–64). |
| `HYPERION_WORKER_KINDS` | all kinds | Comma-separated subset of `eval_run`, `redteam_scan`, `online_eval`, `webhook`, `judge_calibrate`. Empty or unset means every kind. |
| `HYPERION_WORKER_POLL_MS` | `1000` | How long to wait before claiming again when the queue is empty (10–60000). |
| `HYPERION_WORKER_STALE_SECONDS` | `300` | A running job whose lease is older than this is requeued (30–86400). It must be more than twice `HYPERION_WORKER_HEARTBEAT_SECONDS`, or a live job is requeued while it runs. |
| `HYPERION_WORKER_HEARTBEAT_SECONDS` | `30` | How often a running job extends its lease (5–3600). |
| `HYPERION_WORKER_STOP_TIMEOUT_SECONDS` | `30` | On SIGINT or SIGTERM, how long running handlers may finish before they are aborted and their jobs returned to `queued` (1–600). |
| `HYPERION_WORKER_RETENTION_DAYS` | `30` | Traces and spans older than this are deleted hourly. `0` keeps everything. A project's `settings.retentionDays` overrides it. |
| `HYPERION_STRICT_EGRESS` | `false` | When `true`, target, judge and webhook calls may not reach loopback, private, CGNAT, unique-local or multicast addresses. Link-local and cloud-metadata addresses are always refused. |

How many attempts a retryable job gets is not a worker setting: it is the job row's `max_attempts`
(default 5), so a queue written by another process keeps the limit it was given.

## Judges and local CLI runs

| Variable | Meaning |
|---|---|
| `OPENAI_API_KEY` | Default key for an OpenAI-compatible judge or target that references `{{ secrets.OPENAI_API_KEY }}`. |
| `ANTHROPIC_API_KEY` | Same for an Anthropic judge or target. |

A project secret of the same name takes precedence over the process environment inside the worker.

## Telemetry

Telemetry is off, and there is no setting to turn it on: Hyperion sends nothing anywhere.

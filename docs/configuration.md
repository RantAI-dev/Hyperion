# Configuration

Every setting is read from the environment once at startup into one typed value. A missing or
invalid variable stops the process with a message that names the variable; a value is never echoed.
`hyperion serve --with-worker` is one process reading both the server and the worker settings, so
the two tables below are read together.

Names are `SCREAMING_SNAKE_CASE`, the unit is in a name that has one, and booleans are exactly
`true` or `false`.

## Shared

Read by the server, the worker or both.

| Variable | Default | Meaning |
|---|---|---|
| `HYPERION_DATABASE_URL` | — (required) | Postgres URL. Read through `DATABASE_URL` when unset, so a host that already injects one works unchanged. The URL's user is the owner: the process opens an owner pool for migrations and an app pool that `SET ROLE hyperion_app`, so row-level security applies to every request. The role exists once the migrations have run. |
| `HYPERION_ENCRYPTION_KEY` | — (unset) | The AES-256-GCM key for project secrets, embed key secrets and webhook secrets. 64 hex characters (`openssl rand -hex 32`), or base64 of exactly 32 bytes (`openssl rand -base64 32`), standard or URL-safe alphabet, padding optional. When unset or empty, the key is read from `HYPERION_DATA_DIR/encryption.key`. |
| `HYPERION_DATA_DIR` | `./.hyperion` | Where generated local state lives: the encryption key and the response cache. `hyperion serve` and `hyperion migrate` create `encryption.key` here when no key is configured anywhere: 32 random bytes, base64, mode `0600`, written atomically so two processes starting together agree on one key. `hyperion worker` never creates one. Losing the file makes every stored secret unreadable. |
| `HYPERION_MAX_BODY_BYTES` | `10485760` (10 MiB) | The server's largest accepted request body, in bytes: a larger body is `413 payload_too_large` (accepts `1024` to `1073741824`). The worker uses the same number as the largest upstream response it reads. |
| `HYPERION_ALLOW_PRIVATE_NETWORKS` | `false` | `true` lets a target, judge or playground call, and a webhook, alert-channel or judge base URL, resolve to a private, loopback or link-local address, including the names `localhost`, `*.localhost`, `*.local` and `*.internal`. Both the server, which refuses such a URL when it is saved, and the worker, which makes the call, read it, so one value governs both. Keep it `false` for hosted instances; a self-hosted instance whose agents live on its own network sets it; a local Slack catcher on loopback needs it. Metadata and link-local addresses stay blocked either way. |
| `HYPERION_SLACK_WEBHOOK_BASE_URLS` | `https://hooks.slack.com,https://hooks.slack-gov.com` | Comma-separated origins a Slack alert channel's incoming-webhook URL may use, without a trailing slash. The server refuses a URL from another host when a channel is created or updated; the worker posts to the stored URL. Point it at a local catcher, such as `http://127.0.0.1:8099`, to see a delivered message in development. |
| `HYPERION_PAGERDUTY_US_URL` | `https://events.pagerduty.com/v2/enqueue` | The PagerDuty Events API v2 endpoint a channel with `region: us` posts to. |
| `HYPERION_PAGERDUTY_EU_URL` | `https://events.eu.pagerduty.com/v2/enqueue` | The PagerDuty Events API v2 endpoint a channel with `region: eu` posts to. |
| `RUST_LOG` | `info` | `tracing` filter for the server, the worker and `migrate`. One JSON object per line on stdout. |

## Server

| Variable | Default | Meaning |
|---|---|---|
| `HYPERION_LISTEN` | `0.0.0.0:8080` | The `host:port` to bind. `127.0.0.1:8080` keeps the server on the loopback interface; `0.0.0.0:8080` accepts traffic on every interface. `hyperion healthcheck` probes the port named here. |
| `HYPERION_PUBLIC_URL` | — (unset) | The URL people reach this instance at, such as `https://hyperion.example.com`. Must start with `http://` or `https://`. Used for absolute links: the SSO callback (`{url}/v1/auth/sso/callback`, to register at the identity provider), the sign-in link, and the button in a Slack alert. Saving an SSO connection needs it; without it the connection cannot be created, and a Slack alert carries no button. The worker reads it too. |
| `HYPERION_OPEN_SIGNUP` | `false` | `true` lets anyone create an account. `false` allows only the first account on an empty instance; everyone else needs an invitation (`POST /v1/orgs/{orgId}/members`) or the closed-instance error. |
| `HYPERION_COOKIE_SECURE` | `true` | Adds `Secure` to the `hyperion_session` cookie. Keep it `true` behind HTTPS; set `false` only for local development over plain HTTP, where the browser would otherwise drop the cookie. |
| `HYPERION_TRUST_PROXY` | `false` | `true` makes the login throttle read the client address from the first `X-Forwarded-For` entry. Set it only behind a proxy that overwrites that header; otherwise a caller chooses its own address. `false` uses the socket address. |
| `HYPERION_WEB_DIR` | `share/hyperion/web` of an installed release, else unset | Directory holding the built web app (`web/dist`). Served at `/`, with `index.html` as the fallback for client-side routes that are not under `/v1` or `/otlp`. When it is unset and the binary sits at `<prefix>/bin/hyperion` beside `<prefix>/share/hyperion/web`, as the install script lays it out, that directory is used. Otherwise the server serves no web app and unknown paths answer the JSON `404`. |
| `HYPERION_EMBED_DIR` | `share/hyperion/embed` of an installed release, else unset | Directory holding the built embed bundle (`packages/embed/dist`). `GET /embed/hyperion.js` serves `hyperion.js` from it with `Cache-Control: public, max-age=300` and an ETag. Found beside an installed binary the same way as `HYPERION_WEB_DIR`; otherwise unset means that route is a JSON `404`. |
| `HYPERION_GUARD_MAX_TEXT_BYTES` | `65536` | The longest `text` the guard routes accept, in bytes; a longer one is `400 invalid_request` at `/text`. Accepts `1` to `104857600`. |
| `HYPERION_ALLOW_INSECURE_WEBHOOKS` | `false` | `true` lets a webhook use `http://` as well as `https://`. Keep it `false` on an instance reachable from the internet: a signing secret would travel in clear text. |

## Worker

| Variable | Default | Meaning |
|---|---|---|
| `HYPERION_WORKER_ID` | `<hostname>-<pid>` | The lease name stored on a claimed job. Two processes must not share one. The hostname comes from `HOSTNAME`, then `/etc/hostname`, then the word `worker`. |
| `HYPERION_WORKER_CONCURRENCY` | `4` | Handlers in flight at once (1–64). |
| `HYPERION_WORKER_KINDS` | all kinds | Comma-separated subset of `eval_run`, `redteam_scan`, `online_eval`, `webhook`, `alert_delivery`, `judge_calibrate`, `trace_export`. Empty or unset means every kind. A worker without `alert_delivery` claims nothing else in its place: Slack and PagerDuty events wait until a worker with that kind runs. |
| `HYPERION_WORKER_POLL_MS` | `1000` | How long to wait before claiming again when the queue is empty (10–60000). |
| `HYPERION_WORKER_STALE_SECONDS` | `300` | A running job whose lease is older than this is requeued (30–86400). It must be more than twice `HYPERION_WORKER_HEARTBEAT_SECONDS`, or a live job is requeued while it runs. |
| `HYPERION_WORKER_HEARTBEAT_SECONDS` | `30` | How often a running job extends its lease (5–3600). |
| `HYPERION_WORKER_STOP_TIMEOUT_SECONDS` | `30` | On SIGINT or SIGTERM, how long running handlers may finish before they are aborted and their jobs returned to `queued` (1–600). |
| `HYPERION_WORKER_RETENTION_DAYS` | `30` | Traces and spans older than this are deleted hourly. `0` keeps everything. A project's `settings.retentionDays` overrides it. |
| `HYPERION_TRACE_EXPORT_LAG_SECONDS` | `900` | How long after an export window ends before it is queued, so a transaction that started inside the window can still commit and be seen. Accepts `0` to `86400`. A transaction open longer than this can still be missed; see `docs/api.md`. |
| `HYPERION_STRICT_EGRESS` | — (unset) | Deprecated: use `HYPERION_ALLOW_PRIVATE_NETWORKS` instead. It keeps working for existing installs: when it is set and the new variable is not, `true` means private networks are refused and `false` means they are allowed, with one deprecation warning at startup. Setting both to disagreeing values stops the worker before it claims any job. Link-local and cloud-metadata addresses are always refused. |

`hyperion worker` refuses to start without a key: it reads `HYPERION_ENCRYPTION_KEY` or the file the
server wrote, and never invents one, because a key of its own would decrypt nothing.

How many attempts a retryable job gets is not a worker setting: it is the job row's `max_attempts`
(default 5), so a queue written by another process keeps the limit it was given.

## Judges and local CLI runs

| Variable | Meaning |
|---|---|
| `OPENAI_API_KEY` | Default key for an OpenAI-compatible judge or target that references `{{ secrets.OPENAI_API_KEY }}`. |
| `ANTHROPIC_API_KEY` | Same for an Anthropic judge or target. |
| `NO_COLOR` | Set to anything to turn off colour in the local commands' progress output. |
| `HYPERION_TEST_DATABASE_URL` | `cargo test` only: a superuser Postgres URL the test harness creates throwaway databases on. `scripts/dev-db.sh` prints one. The binary never reads it. |

A project secret of the same name takes precedence over the process environment inside the worker.

## Behaviour that does not have a variable

- **Request timeout** is 30 seconds. A request still running after that answers `504 timeout`; the
  handler's transaction rolls back.
- **Playground target timeout** is 25 seconds at the adapter, inside the 30-second server timeout, so
  the adapter gives up first and answers `504 timeout` instead of a call being cut off upstream while
  it is still running and billing. A playground also makes at most 60 calls per project per minute.
- **Session lifetime** is 30 days, slid forward at most once a day on use.
- **Login throttle** is 10 failures per email and 50 per client address, each per 15 minutes, kept in
  memory for the process that served the attempts. A restart forgets the failures; a deployment with
  several server processes throttles per process. The address comes from the socket, or from
  `X-Forwarded-For` when `HYPERION_TRUST_PROXY=true`.
- **API keys** are `hyp_sk_` followed by 32 base62 characters, stored as SHA-256 plus a display
  prefix. `last_used_at` is written at most once a minute.
- **Embed tokens** are HS256 JWTs signed with an embed key secret, valid for at most one hour, with
  30 seconds of clock leeway.
- **Health** is `GET /healthz` (`200 {"status":"ok"}`, checks nothing) and `GET /readyz` (`200`
  ready, `503 unavailable` while Postgres is unreachable). Both are unversioned and need no
  credentials.
- **Exit codes** are `0` success, `1` a failed gate or health check, `2` a configuration problem,
  `3` a run, database or server failure.
- **Trace export** is configured per project, not by an environment variable. An org admin stores
  an S3-compatible endpoint, region, bucket, prefix, an access key and a secret (both encrypted with
  `HYPERION_ENCRYPTION_KEY`), `pathStyle` for MinIO, a `schedule` of `hourly` or `daily`, and
  `isEnabled`. The worker writes one gzip JSON Lines object per window and kind at
  `{prefix}/traces/dt=YYYY-MM-DD/hour=HH/{window}.jsonl.gz` and the same for `spans`, then advances
  the destination's watermark. A window that fails keeps the watermark and is retried; after the
  queue gives up, `lastError` is set. The stored traces are already redacted by the ingest rules, so
  the export writes exactly what the trace API serves. Requests use the worker's egress rules, so a
  MinIO on a private network needs `HYPERION_ALLOW_PRIVATE_NETWORKS=true`. An `http://` endpoint is
  accepted only with that switch; otherwise use `https://`.
- **Telemetry** is off, and there is no setting to turn it on: Hyperion sends nothing anywhere.

## Starting a new instance

With Docker, which is the whole product in one container:

```bash
docker compose up
```

That migrates the database, generates `/data/encryption.key` on first start, and serves the API,
the web app and the worker. Open <http://localhost:8080> and create the first account: the first
user is the instance admin and owns the first organisation.

The compose defaults suit one machine over plain HTTP. Before anyone else can reach the
instance, set these in a `.env` file next to `compose.yaml`:

| Variable | Why |
|---|---|
| `POSTGRES_PASSWORD` | The default is `hyperion`. Postgres is published on `127.0.0.1` only, but the password is also the server's. |
| `HYPERION_ENCRYPTION_KEY` | 64 hex characters (`openssl rand -hex 32`), kept somewhere other than the `/data` volume. |
| `HYPERION_COOKIE_SECURE=true` | Behind HTTPS. The compose default is `false` so a local browser keeps the session cookie. |
| `HYPERION_PUBLIC_URL` | The address people use, for links in reports and webhooks. |
| `HYPERION_PORT` | The host port, if `8080` is taken. |

The key file is refused if it is a symbolic link, and narrowed to mode `0600` with a warning if
other users can read it.

Without Docker, with a Postgres you already run:

```bash
export HYPERION_DATABASE_URL=postgres://hyperion:hyperion@localhost:5432/hyperion
export HYPERION_ENCRYPTION_KEY="$(openssl rand -hex 32)"   # or let migrate create the key file
hyperion migrate
hyperion serve --with-worker
```

For a Kubernetes install, the Helm chart and its backup, restore and upgrade procedure are in
`docs/deploy.md`.

`hyperion migrate` applies `migrations/*.sql` in order and prints the schema version it reached;
it also creates the `hyperion_app` role the server switches to. Set `HYPERION_ENCRYPTION_KEY`
yourself in production: the generated file is only as durable as `HYPERION_DATA_DIR`, and losing it
makes every stored secret unreadable.

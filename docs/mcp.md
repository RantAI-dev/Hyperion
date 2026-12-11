# The MCP server

Hyperion serves thirty-four [Model Context Protocol](https://modelcontextprotocol.io/) tools, so a
coding agent — Claude Code, Cursor, Codex — can read traces, run evals and red-team scans, record
feedback and change prompts without a human copying text between the terminal and the web app. Each tool is one call to the existing
REST API: auth, tenancy, scopes, rate limits, validation, audit and error bodies stay exactly as
the API defines them. Nothing here is a second copy of any of those rules.

Two transports share the one tool table:

1. **Streamable HTTP at `/v1/mcp`**, on the `hyperion serve` process. A tool call dispatches into
   the same axum router in process (no socket), forwarding the caller's `Authorization` header.
2. **stdio under `hyperion mcp --url <base>`**. The binary speaks MCP on standard input and output
   and calls the server over HTTP with the key. Logs go to stderr, never to stdout.

## Creating a key

Settings → API keys → **Create**. A *project* key is tied to one project; an *org-level* key
(admin scope, held by operators) reaches every project in its org. The secret is shown once.

| Scope | What it allows |
|---|---|
| `ingest` | OTLP trace ingest, and `add_scores` |
| `read` | The read tools below |
| `write` | The write tools below, on top of `read` |
| `admin` | Everything, including org-level endpoints |

The write tools refuse a `read`-only key with `403 permission_denied`, which arrives as a tool
error, not a protocol error.

### Which project?

A project-scoped key runs every tool against its own project; tools then take no `projectId`.
An org-level key carries no project, so every tool takes an optional `projectId` and one is
required when the key is org-level. The server discovers the key's project with
`GET /v1/identity`, which answers with the key's `orgId`, `projectId` and `scopes`. If the key
has no project and the call carries no `projectId`, the tool answers with an error that says so
instead of guessing.

Only API keys drive the tools. A session cookie or an embed token against `/v1/mcp` is
`401 unauthenticated` with the standard error body, because a browser cookie must not drive tools
(it is CSRF-able by any page the user visits).

## Wiring up an agent

Point the agent's MCP client at one of the two transports. In all three examples the base is your
instance, such as `http://localhost:8080`.

### Claude Code

Remote, over streamable HTTP (the key rides in the Authorization header):

```sh
claude mcp add --transport http hyperion http://localhost:8080/v1/mcp \
  --header "Authorization: Bearer hyp_sk_..."
```

Local, over stdio (the key comes from `HYPERION_API_KEY`, never from a flag, so it cannot land
in shell history or process lists):

```sh
claude mcp add hyperion -- hyperion mcp --url http://localhost:8080
```

with `HYPERION_API_KEY` set in the environment the agent runs in.

### Cursor

`~/.cursor/mcp.json`, remote:

```json
{
  "mcpServers": {
    "hyperion": {
      "url": "http://localhost:8080/v1/mcp",
      "headers": {
        "Authorization": "Bearer hyp_sk_..."
      }
    }
  }
}
```

Local, over stdio:

```json
{
  "mcpServers": {
    "hyperion": {
      "command": "hyperion",
      "args": ["mcp", "--url", "http://localhost:8080"],
      "env": {
        "HYPERION_API_KEY": "hyp_sk_..."
      }
    }
  }
}
```

### Codex

`~/.codex/config.toml`, local over stdio:

```toml
[mcp_servers.hyperion]
command = "hyperion"
args = ["mcp", "--url", "http://localhost:8080"]

[mcp_servers.hyperion.env]
HYPERION_API_KEY = "hyp_sk_..."
```

For a remote server, the same `mcp_servers` entry takes `url = "http://localhost:8080/v1/mcp"`
instead of `command` and `args`, and the key goes in an `http_headers` table instead of `env`.

## Tools

Reads are annotated `readOnlyHint: true`. No tool deletes anything. `cancel_run` is the one
write marked `destructiveHint`, because a cancelled run cannot be resumed. Only
`put_suite_source`, `run_gate` and `set_prompt_label` are idempotent, so repeating the others
creates a second run, scan, case, version, score or item. `start_redteam_scan`, `replay_trace`
and `run_playground` call the agent under test, so they carry `openWorldHint: true` and can
spend money. Error content is the API's
JSON as text; an API error is a tool result with `isError: true` carrying the error `code`,
`message` and field errors, never a protocol error.

### Reads

| Tool | What it answers |
|---|---|
| `list_traces` | Traces, newest first, by `sessionId`, `targetKey`, `status`, free text `q`, `from`/`to`, `hasFeedback`. |
| `get_trace` | One trace with spans, scores and feedback, by row id or W3C trace id. |
| `list_sessions` | Conversation sessions with trace counts. |
| `get_session` | Every trace of one session, oldest first. |
| `list_targets` | Targets with their latest versions. |
| `list_suites` | Suites, including inherited org and platform ones, with case counts. |
| `get_suite_source` | One suite's YAML source. |
| `list_runs` | Runs, newest first, with summaries and gate results. |
| `get_run` | A run's status, summary, cost, gate result and comparison. |
| `compare_runs` | The pass-rate delta and per-case regressions against a baseline. |
| `list_prompts` | Prompts with latest versions and labels. |
| `get_prompt` | A prompt by key, latest or one `label` or `version`. |
| `list_datasets` | Datasets. |
| `list_run_trials` | Every trial of a run: output, pass or fail, error, latency, cost, trace id and scores. |
| `get_overview` | Each live target with its latest version, latest and previous run, pass-rate change and open alerts. |
| `list_alerts` | Alerts the SLOs raised, by `state` (`firing` or `resolved`). |
| `list_judges` | LLM judges, the project default, and agreement with human labels. |
| `get_redteam_catalog` | Red-team plugins, strategies and languages, in `en` or `id`. |
| `list_redteam_scans` | Red-team scans, newest first, with status and finding counts. |
| `get_redteam_scan` | One scan with its findings and the frameworks each maps to. |

### Writes (need a key with `write`)

| Tool | What it does |
|---|---|
| `put_suite_source` | Write a suite's YAML by key; returns `{suite, isChanged}`, `false` when unchanged. |
| `start_run` | Start a run by suite/target id or key; returns the run for polling with `get_run`. |
| `run_gate` | Evaluate a finished run against its thresholds; `waitSeconds` (max 25) waits for it. |
| `trace_to_case` | Turn a trace into a case in a suite. |
| `create_prompt_version` | Add a version to a prompt by key. |
| `set_prompt_label` | Move a label such as `production` to another version. |
| `add_dataset_items` | Append items to a dataset, at most 1000 per call. |
| `cancel_run` | Stop a queued or running run. |
| `add_feedback` | A thumb up or down on a trace; a thumb down queues the trace for review. |
| `add_scores` | Scores on production traces, 1 to 100 per call (`ingest` is enough). |
| `start_redteam_scan` | Attack a target by id or key with plugins, strategies and languages from the catalog. |
| `publish_target_version` | Record a new target version; the bound suites queue their runs. |
| `replay_trace` | Send a trace's input to a target version again; the answer is not stored. |
| `run_playground` | Call a project target once with messages and variables; the answer is not stored. |

### Left out on purpose

The web app and the REST API can do more than these tools. Some of it stays out of reach of an
agent because one prompt injection in a trace it reads could otherwise take over the org:

- API keys, members, SSO, SCIM, embed keys and secrets. A tool that can mint a key or read a
  secret would hand them to whoever wrote the text the agent is reading.
- The playground's ad-hoc `targetConfig`. It can send the project's secrets to any address, so
  `run_playground` takes only a project target.
- Anything that deletes: suites, cases, webhooks, alert channels.

Judges, online evaluators, SLOs, alert channels, webhooks, trace exports, guard policies and
annotation queues are configured in the web app.

## Limits

- One tool call is one API request, so the server's body limit (`HYPERION_MAX_BODY_BYTES`) and
  the 30-second request timeout apply to it. A run that has not finished within 30 seconds is a
  `504 timeout` tool error; `run_gate` waits at most 25 seconds by its own rule, and a playground
  or replay call gives up on the target after 25 seconds.
- `replay_trace` and `run_playground` share the playground's budget of 60 calls per project per
  minute; past it the tool error is `rate_limited`.
- Tool calls are paginated by the API's `cursor` and `limit`. A tool returns one page and never
  walks the rest, so ask for the next page with `cursor` when needed.
- Every call first asks `GET /v1/identity` whether the key names a project, unless the call
  already passed `projectId`. One extra in-process dispatch per call; over stdio, one extra HTTP
  request to the same server.
- The HTTP transport does not restrict `Host` headers (rmcp's default only allows loopback);
  instances sit behind reverse proxies with public hostnames, and the API key is the
  authentication on every route.

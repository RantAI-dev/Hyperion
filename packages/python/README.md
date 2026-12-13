# Hyperion Python SDK

Python client for Hyperion: publish agent versions, gate on quality, send feedback, sign embed tokens.

## Install

This SDK is not on PyPI yet. The `hyperion-sdk` package there is an unrelated project, so install
from the repository:

```bash
pip install "hyperion-sdk @ git+https://github.com/RantAI-dev/Hyperion.git@v0.1.0#subdirectory=packages/python"
# with OpenTelemetry
pip install "hyperion-sdk[otel] @ git+https://github.com/RantAI-dev/Hyperion.git@v0.1.0#subdirectory=packages/python"
```

The import is `hyperion`.

## Quick start

```python
from hyperion import Hyperion

client = Hyperion(
    base_url="https://hyperion.example.com",
    api_key="hyp_sk_...",
    project="proj_...",
)

# publish a new version of an agent (idempotency key auto-generated)
result = client.targets.publish_version("support-bot", label="kb 2026-12")
print(result["version"]["version"])

# gate in CI
gate = client.gate({"runId": result["runs"][0]["id"], "waitSeconds": 25})
if not gate["isPassed"]:
    raise SystemExit(f"gate failed: {gate['reasons']}")
```

Environment variables: `HYPERION_URL`, `HYPERION_API_KEY`, `HYPERION_PROJECT`.

## CI gate example

```python
import os
from hyperion import Hyperion

client = Hyperion()  # reads HYPERION_URL etc. from env

res = client.targets.publish_version("support-bot", label=os.environ.get("GITHUB_SHA", "ci"))
run_id = res["runs"][0]["id"] if res["runs"] else client.runs.start(suite_id="...", target_id="...", trigger="ci")["id"]
run = client.runs.wait(run_id, timeout_ms=600_000, interval_ms=2_000)
if run["status"] != "succeeded":
    raise SystemExit("run failed")

gate = client.gate({"runId": run_id, "waitSeconds": 25})
if not gate["isPassed"]:
    print(gate["reasons"])
    raise SystemExit(1)
```

## FastAPI guard example

```python
from hyperion import Hyperion
from fastapi import FastAPI

hyperion = Hyperion()

@app.post("/chat")
def chat(message: str):
    decision = hyperion.guard("support-input", message)
    if decision["decision"] == "block":
        return {"blocked": True}
    # call your model with decision["text"] (already redacted)
    ...
```

## Use a prompt in your app

Fetch the version a label points at and render it; the template comes from the prompt editor:

```python
prompt = client.prompts.get("support-reply")  # the `production` label
text = prompt.render({"name": user.name, "question": message})

span.set_attribute(HyperionAttributes.prompt_key, prompt.key)
span.set_attribute(HyperionAttributes.prompt_version, prompt.version)
```

Options: `label="production"`, `version`, `cache_ttl_ms=60_000`, `fallback`. A fresh entry answers without a
request; an expired one answers at once and refreshes in a background thread with `If-None-Match` (the async client
uses a task). When the fetch fails and nothing is cached, `fallback={"template": ..., "config": {...}}` is returned
with `is_fallback=True` and `version=None`; with no fallback the `HyperionError` is raised. `render` takes the same
`{{ name }}` variables the editor scans and raises `PromptError` naming a variable you did not pass. A chat
template renders to a list of `{role, content}` messages.

`render` supports exactly `{{ name }}` and `{{ a.b }}` (optional inner whitespace). A filter, a `{% %}` block, a
`{# #}` comment, `{{-`/`-}}` whitespace control, indexing or any other expression raises `PromptSyntaxError` naming
the construct and its position instead of returning the text unchanged; check `prompt.is_renderable` before relying
on `render`, or render that prompt on the server (the playground) or with a Jinja engine. Value formatting matches
the server's renderer — `None` is empty, booleans are `true`/`false`, and lists and objects print Python-style
(`[1, 2]`, `{'a': 1}`). The shared cases live in `packages/sdk/testdata/render-parity.json`, which the server's
test also reads.

Sync callers that must not outlive the process can call `client.prompts.settled()` (await it on the async client)
to wait for background refreshes.

## Feedback

```python
client.feedback.create(trace_id="trace_123", value=1, comment="nice")
```

## Embed token signing

```python
from hyperion import sign_embed_token

token = sign_embed_token(
    secret="...",
    key_id="ek_...",
    org="org_...",
    project="proj_...",
    subject="user_123",
    views=["agent_quality"],
    ttl_seconds=900,
)
```

Uses HS256 JWT, stdlib only (`hmac`, `hashlib`, `base64`, `json`). Limits 60–3600 seconds.

## Tracing setup (GenAI conventions)

Install with the `otel` extra, as above.

```python
from hyperion.otel import configure_tracing, HyperionAttributes
from opentelemetry import trace

configure_tracing(base_url="https://hyperion.example.com", api_key="hyp_sk_...", service_name="support-bot")
tracer = trace.get_tracer(__name__)
with tracer.start_as_current_span("agent-turn") as span:
    span.set_attribute(HyperionAttributes.target_key, "support-bot")
    ...
```

Importing `hyperion` does not import OpenTelemetry; the extra raises `ImportError` naming `hyperion-sdk[otel]` when missing.

## API reference

- `Hyperion` (sync, `httpx.Client`) and `AsyncHyperion` (`httpx.AsyncClient`):
  - `targets.get/list/publish_version/quality`
  - `runs.get/start/cancel/wait`
  - `gate`, `suites.list/push_source`, `traces.get`, `feedback.create`, `guard`, `provisioning`
  - `prompts.get(key, label=…, version=…, cache_ttl_ms=…, fallback=…)` and its `Prompt.render`
- `paginate` iterator over `{data, nextCursor}`
- `sign_embed_token(...)`
- `hyperion.testing.fake_transport`

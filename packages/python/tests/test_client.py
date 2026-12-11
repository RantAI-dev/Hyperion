"""Tests mirroring client.test.ts (sync and async)."""

import httpx
import pytest

from hyperion import Hyperion
from hyperion.http import HyperionError
from hyperion.otel import otlp_exporter_config


def client_with(transport, project: str | None = "p1"):  # type: ignore[no-untyped-def]
    return Hyperion(
        base_url="https://h.example", api_key="hyp_sk_x", project=project, transport=transport
    )


def test_publish_version_posts_with_idempotency_key():
    def handler(req: httpx.Request):
        assert req.method == "POST"
        assert str(req.url) == "https://h.example/v1/projects/p1/targets/support%20bot/versions"
        assert req.headers.get("Idempotency-Key")
        return httpx.Response(201, json={"version": {"version": 3}, "runs": []})

    c = client_with(httpx.MockTransport(handler))
    result = c.targets.publish_version("support bot", {"label": "kb 2026-12"})
    assert result["version"]["version"] == 3


def test_publish_version_snake_case_args_convert_to_camel():
    captured = {}

    def handler(req: httpx.Request):
        import json

        captured["body"] = json.loads(req.content)
        return httpx.Response(201, json={"version": {"version": 1}, "runs": []})

    c = client_with(httpx.MockTransport(handler))
    c.targets.publish_version(
        "bot", label="x", model="gpt-4o", kb_snapshot_hash="h1", change_kinds=["a"]
    )
    assert captured["body"]["kbSnapshotHash"] == "h1"
    assert captured["body"]["changeKinds"] == ["a"]


def test_project_required():
    def handler(req):
        return httpx.Response(200, json={})

    c = client_with(httpx.MockTransport(handler), project=None)
    # monkeypatch env to not have project

    with pytest.raises(TypeError):
        c.targets.get("x")


def test_paginate_follows_next_cursor():
    seq = [
        httpx.Response(200, json={"data": [{"id": "a"}], "nextCursor": "c1"}),
        httpx.Response(200, json={"data": [{"id": "b"}], "nextCursor": None}),
    ]
    urls = []

    def handler(req):
        urls.append(str(req.url))
        return seq.pop(0)

    c = client_with(httpx.MockTransport(handler))
    ids = [t["id"] for t in c.targets.list()]
    assert ids == ["a", "b"]
    assert "cursor=c1" in urls[1]


def test_runs_wait_polls_until_terminal():
    seq = [
        httpx.Response(200, json={"id": "r1", "status": "queued"}),
        httpx.Response(200, json={"id": "r1", "status": "running"}),
        httpx.Response(200, json={"id": "r1", "status": "succeeded"}),
    ]

    def handler(req):
        return seq.pop(0)

    c = client_with(httpx.MockTransport(handler))
    done = c.runs.wait("r1", timeout_ms=600_000, interval_ms=1)
    assert done["status"] == "succeeded"


def test_runs_wait_gives_up():
    def handler(req):
        return httpx.Response(200, json={"id": "r1", "status": "running"})

    c = client_with(httpx.MockTransport(handler))
    with pytest.raises(HyperionError) as ei:
        c.runs.wait("r1", timeout_ms=0, interval_ms=5)
    assert ei.value.code == "run_not_finished"


def test_gate_and_runs_start():
    bodies = []

    def handler(req: httpx.Request):
        import json

        bodies.append(json.loads(req.content) if req.content else {})
        if "gate" in str(req.url):
            return httpx.Response(200, json={"isPassed": True, "reasons": []})
        return httpx.Response(202, json={"id": "r1", "status": "queued"})

    c = client_with(httpx.MockTransport(handler))
    c.gate({"runId": "r1", "waitSeconds": 25})
    c.runs.start(suite_id="s1", target_id="t1", trigger="ci")
    assert bodies[0] == {"runId": "r1", "waitSeconds": 25}
    assert bodies[1]["trigger"] == "ci"


def test_push_source_sends_yaml():
    seen = {}

    def handler(req: httpx.Request):
        seen["method"] = req.method
        seen["url"] = str(req.url)
        seen["ctype"] = req.headers.get("Content-Type")
        seen["body"] = req.content.decode()
        return httpx.Response(200, json={"suite": {}, "isChanged": True})

    c = client_with(httpx.MockTransport(handler))
    c.suites.push_source("support-bot", "key: support-bot\n", target_key="support-bot")
    assert seen["method"] == "PUT"
    assert (
        seen["url"]
        == "https://h.example/v1/projects/p1/suites/by-key/support-bot/source?targetKey=support-bot"
    )
    assert seen["ctype"] == "application/yaml"
    assert seen["body"] == "key: support-bot\n"


def test_provisioning_not_project_scoped():
    def handler(req: httpx.Request):
        assert str(req.url) == "https://h.example/v1/provisioning/orgs/tenant-7"
        return httpx.Response(200, json={"id": "o"})

    c = client_with(httpx.MockTransport(handler), project=None)
    c.provisioning.upsert_org("tenant-7", name="Tenant 7")


def test_guard_posts_and_returns():
    bodies = []

    def handler(req: httpx.Request):
        import json

        bodies.append(json.loads(req.content))
        assert req.method == "POST"
        assert str(req.url) == "https://h.example/v1/projects/p1/guard/support%20input"
        return httpx.Response(
            200,
            json={
                "decision": "block",
                "text": "mail [REDACTED:email]",
                "violations": [
                    {
                        "metric": "prompt_injection",
                        "reason": "Text shows a prompt injection attempt.",
                    }
                ],
                "latencyMs": 3,
            },
        )

    c = client_with(httpx.MockTransport(handler))
    d = c.guard("support input", "mail ada@example.com", trace_id="t1")
    assert d["decision"] == "block"
    assert d["violations"][0]["metric"] == "prompt_injection"
    assert bodies[0] == {"text": "mail ada@example.com", "traceId": "t1"}


def test_guard_omits_trace_id():
    def handler(req: httpx.Request):
        import json

        assert json.loads(req.content) == {"text": "hi"}
        return httpx.Response(
            200, json={"decision": "allow", "text": "hi", "violations": [], "latencyMs": 1}
        )

    c = client_with(httpx.MockTransport(handler))
    c.guard("support-input", "hi")


def test_otlp_exporter_config():
    assert otlp_exporter_config(base_url="https://h.example/", api_key="hyp_sk_i") == {
        "url": "https://h.example/otlp/v1/traces",
        "headers": {"Authorization": "Bearer hyp_sk_i"},
    }


def test_feedback_create():
    captured = {}

    def handler(req: httpx.Request):
        import json

        captured["body"] = json.loads(req.content)
        return httpx.Response(201, json={"id": "f1"})

    c = client_with(httpx.MockTransport(handler))
    c.feedback.create(trace_id="t1", value=1, comment="ok")
    assert captured["body"] == {"traceId": "t1", "value": 1, "comment": "ok"}


def test_scores_create_posts_batch():
    captured = {}

    def handler(req: httpx.Request):
        import json

        captured["body"] = json.loads(req.content)
        captured["key"] = req.headers.get("Idempotency-Key")
        return httpx.Response(
            201,
            json={
                "data": [
                    {
                        "id": "s1",
                        "metric": "spawn_answer",
                        "value": 0.8,
                        "isPassed": True,
                        "source": "code",
                    }
                ],
                "nextCursor": None,
            },
        )

    c = client_with(httpx.MockTransport(handler))
    scores = c.scores.create([{"traceId": "t1", "metric": "spawn_answer", "value": 0.8}])
    assert scores[0]["metric"] == "spawn_answer"
    assert scores[0]["source"] == "code"
    assert captured["key"]
    assert captured["body"] == {
        "scores": [{"traceId": "t1", "metric": "spawn_answer", "value": 0.8}]
    }


def test_traces_get_and_targets_get_quality_runs_get_cancel():
    seq = [
        httpx.Response(200, json={"id": "t"}),
        httpx.Response(200, json={"id": "t1"}),
        httpx.Response(200, json={"data": [{"version": {}, "runs": []}]}),
        httpx.Response(200, json={"id": "r1"}),
        httpx.Response(200, json={"id": "r1"}),
    ]

    def handler(req):
        return seq.pop(0)

    c = client_with(httpx.MockTransport(handler))
    assert c.traces.get("trace")["id"] == "t"
    assert c.targets.get("bot")["id"] == "t1"
    assert c.targets.quality("bot")[0]["version"] == {}
    assert c.runs.get("r1")["id"] == "r1"
    assert c.runs.cancel("r1")["id"] == "r1"


def test_env_fallback():
    import os

    os.environ["HYPERION_URL"] = "https://env.example"
    os.environ["HYPERION_API_KEY"] = "hyp_sk_env"
    os.environ["HYPERION_PROJECT"] = "envp"
    try:

        def handler(req):
            return httpx.Response(200, json={"id": "x"})

        c = Hyperion(transport=httpx.MockTransport(handler))
        assert c.runs.get("r1")["id"] == "x"
    finally:
        del os.environ["HYPERION_URL"]
        del os.environ["HYPERION_API_KEY"]
        del os.environ["HYPERION_PROJECT"]


def test_users_list_filters_and_get_encodes_the_id():
    urls: list[str] = []
    seq = [
        httpx.Response(
            200,
            json={"data": [{"externalUserId": "user-a"}], "nextCursor": "c1"},
        ),
        httpx.Response(
            200,
            json={"data": [{"externalUserId": "user-b"}], "nextCursor": None},
        ),
        httpx.Response(200, json={"externalUserId": "user-a", "recentSessions": []}),
    ]

    def handler(req):
        urls.append(str(req.url))
        return seq.pop(0)

    c = client_with(httpx.MockTransport(handler))
    ids = [
        user["externalUserId"]
        for user in c.users.list(from_="2026-01-01T00:00:00.000Z", q="user-a", sort="cost", limit=1)
    ]
    assert ids == ["user-a", "user-b"]
    assert "/v1/projects/p1/users?" in urls[0]
    assert "sort=cost" in urls[0]
    assert "q=user-a" in urls[0]
    assert "limit=1" in urls[0]
    assert "cursor=c1" in urls[1]

    detail = c.users.get("a b/c")
    assert detail["externalUserId"] == "user-a"
    assert urls[2].endswith("/v1/projects/p1/users/a%20b%2Fc")

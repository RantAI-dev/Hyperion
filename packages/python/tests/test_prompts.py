"""Prompt delivery: fetch by label, cache, revalidate, fallback and render."""

from __future__ import annotations

import json
import threading
from pathlib import Path
from typing import Any

import httpx
import pytest

from hyperion import (
    AsyncHyperion,
    Hyperion,
    PromptError,
    PromptSyntaxError,
    render_template,
)
from hyperion.http import HyperionError
from hyperion.otel import HyperionAttributes
from hyperion.types import ChatMessage

CLOCK = [0.0]

PARITY_FILE = Path(__file__).resolve().parents[2] / "sdk" / "testdata" / "render-parity.json"


def version(number: int, template: Any = "Hello {{ name }}") -> dict[str, Any]:
    return {
        "id": f"pv{number}",
        "version": number,
        "template": template,
        "variables": ["name"],
        "model": "gpt-4o-mini",
        "params": {"temperature": 0.2},
        "note": "",
        "createdAt": "2026-12-11T00:00:00.000Z",
    }


def detail(number: int = 1, template: Any = "Hello {{ name }}") -> dict[str, Any]:
    return {
        "id": "pr1",
        "key": "reply",
        "name": "Reply",
        "description": "",
        "latestVersion": number,
        "labels": {"production": number},
        "createdAt": "2026-12-11T00:00:00.000Z",
        "updatedAt": "2026-12-11T00:00:00.000Z",
        "versions": [version(number, template)],
    }


def client(handler: Any) -> Hyperion:
    return Hyperion(
        base_url="https://h.example",
        api_key="k",
        project="p1",
        transport=httpx.MockTransport(handler),
        now=lambda: CLOCK[0],
    )


def test_fetches_the_production_label_and_renders() -> None:
    CLOCK[0] = 0.0
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json=detail(), headers={"ETag": '"v1"'})

    prompt = client(handler).prompts.get("reply")
    assert prompt.version == 1
    assert prompt.is_fallback is False
    assert prompt.variables == ["name"]
    assert prompt.config == {"temperature": 0.2, "model": "gpt-4o-mini"}
    assert prompt.render({"name": "Ada"}) == "Hello Ada"
    assert str(seen[0].url) == "https://h.example/v1/projects/p1/prompts/reply?label=production"
    assert seen[0].headers.get("If-None-Match") is None


def test_a_fresh_entry_is_served_without_a_request() -> None:
    CLOCK[0] = 0.0
    calls = 0

    def handler(request: httpx.Request) -> httpx.Response:
        nonlocal calls
        calls += 1
        return httpx.Response(200, json=detail())

    c = client(handler)
    c.prompts.get("reply")
    CLOCK[0] = 59_999.0
    c.prompts.get("reply")
    assert calls == 1


def test_an_expired_entry_refreshes_in_the_background_and_a_304_extends_it() -> None:
    CLOCK[0] = 0.0
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        if len(seen) == 1:
            return httpx.Response(200, json=detail(), headers={"ETag": '"v1"'})
        return httpx.Response(304, headers={"ETag": '"v1"'})

    c = client(handler)
    c.prompts.get("reply")
    CLOCK[0] = 60_000.0
    stale = c.prompts.get("reply")
    assert stale.version == 1
    c.prompts.settled()
    assert len(seen) == 2
    assert seen[1].headers.get("If-None-Match") == '"v1"'
    CLOCK[0] = 119_999.0
    c.prompts.get("reply")
    assert len(seen) == 2


def test_a_refresh_returns_the_new_version() -> None:
    CLOCK[0] = 0.0
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        number = 1 if len(seen) == 1 else 2
        return httpx.Response(200, json=detail(number), headers={"ETag": f'"v{number}"'})

    c = client(handler)
    assert c.prompts.get("reply").version == 1
    CLOCK[0] = 60_000.0
    assert c.prompts.get("reply").version == 1
    c.prompts.settled()
    assert c.prompts.get("reply").version == 2


def test_concurrent_callers_share_one_refresh() -> None:
    CLOCK[0] = 0.0
    calls: list[str] = []
    release = threading.Event()
    refresh_started = threading.Event()

    def handler(request: httpx.Request) -> httpx.Response:
        calls.append(str(request.url))
        if len(calls) == 1:
            return httpx.Response(200, json=detail(), headers={"ETag": '"v1"'})
        refresh_started.set()
        release.wait(5)
        return httpx.Response(304, headers={"ETag": '"v1"'})

    c = client(handler)
    c.prompts.get("reply")
    CLOCK[0] = 60_000.0
    first = threading.Thread(target=c.prompts.get, args=("reply",))
    first.start()
    assert refresh_started.wait(5)
    # The second caller finds the entry expired and the refresh already in flight.
    c.prompts.get("reply")
    release.set()
    first.join()
    c.prompts.settled()
    assert len(calls) == 2


def test_an_expired_entry_survives_a_failed_refresh() -> None:
    CLOCK[0] = 0.0
    seen = 0

    def handler(request: httpx.Request) -> httpx.Response:
        nonlocal seen
        seen += 1
        if seen == 1:
            return httpx.Response(200, json=detail())
        raise httpx.ConnectError("offline", request=request)

    c = client(handler)
    assert c.prompts.get("reply").version == 1
    CLOCK[0] = 60_000.0
    assert c.prompts.get("reply").version == 1
    c.prompts.settled()


def test_no_entry_and_no_fallback_raises_the_api_error() -> None:
    CLOCK[0] = 0.0

    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(
            404,
            json={"error": {"code": "not_found", "message": "Not found.", "requestId": "r1"}},
        )

    with pytest.raises(HyperionError) as raised:
        client(handler).prompts.get("reply")
    assert raised.value.code == "not_found"
    assert raised.value.status == 404


def test_a_failed_first_fetch_uses_the_fallback() -> None:
    CLOCK[0] = 0.0

    def handler(request: httpx.Request) -> httpx.Response:
        raise httpx.ConnectError("offline", request=request)

    prompt = client(handler).prompts.get(
        "reply", fallback={"template": "Hi {{ name }}", "config": {"model": "gpt-4o-mini"}}
    )
    assert prompt.is_fallback is True
    assert prompt.version is None
    assert prompt.key == "reply"
    assert prompt.config == {"model": "gpt-4o-mini"}
    assert prompt.variables == ["name"]
    assert prompt.render({"name": "Ada"}) == "Hi Ada"


def test_render_fails_on_a_missing_variable_and_names_it() -> None:
    CLOCK[0] = 0.0

    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json=detail())

    prompt = client(handler).prompts.get("reply")
    with pytest.raises(PromptError) as raised:
        prompt.render({})
    assert "name" in str(raised.value)


def test_a_chat_template_keeps_every_role() -> None:
    CLOCK[0] = 0.0
    template: list[ChatMessage] = [
        {"role": "system", "content": "You help {{ name }}."},
        {"role": "user", "content": "{{ question }}"},
    ]

    def handler(request: httpx.Request) -> httpx.Response:
        return httpx.Response(200, json=detail(1, template))

    prompt = client(handler).prompts.get("reply")
    assert prompt.render({"name": "Ada", "question": "Why?"}) == [
        {"role": "system", "content": "You help Ada."},
        {"role": "user", "content": "Why?"},
    ]


def test_an_exact_version_sends_version_and_no_label() -> None:
    CLOCK[0] = 0.0
    seen: list[httpx.Request] = []

    def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        return httpx.Response(200, json=detail(2))

    prompt = client(handler).prompts.get("reply", version=2)
    assert prompt.version == 2
    assert str(seen[0].url) == "https://h.example/v1/projects/p1/prompts/reply?version=2"


def test_the_prompt_attributes_join_the_hyperion_attributes() -> None:
    assert HyperionAttributes.prompt_key == "hyperion.prompt.key"
    assert HyperionAttributes.promptVersion == "hyperion.prompt.version"


def test_every_shared_parity_case_renders_as_the_real_renderer_does() -> None:
    table = json.loads(PARITY_FILE.read_text())
    cases = table["cases"]
    assert len(cases) > 20
    for case in cases:
        if "error" in case:
            with pytest.raises(PromptError) as raised:
                render_template(case["template"], case["vars"])
            assert case["name"] in str(raised.value)
        else:
            assert render_template(case["template"], case["vars"]) == case["expected"]


def test_a_filter_is_rejected_with_its_construct_and_position() -> None:
    with pytest.raises(PromptSyntaxError) as raised:
        render_template("Hello {{ name | upper }}", {"name": "ada"})
    assert raised.value.construct == "| filter"
    assert raised.value.position == 14
    assert "position 14" in str(raised.value)
    assert "Jinja" in str(raised.value)


@pytest.mark.parametrize(
    ("template", "construct", "position"),
    [
        ("{% if flag %}yes{% endif %}", "{% block", 0),
        ("{# a note #}hi", "{# comment", 0),
        ("a {{- name -}} b", "{{- whitespace control", 2),
        ("{{ items[0] }}", "[…] indexing", 8),
        ("{{ 3.0 }}", "expression", 0),
    ],
)
def test_unsupported_syntax_is_rejected(template: str, construct: str, position: int) -> None:
    with pytest.raises(PromptSyntaxError) as raised:
        render_template(template, {"name": "ada", "items": ["a"], "flag": True})
    assert raised.value.construct == construct
    assert raised.value.position == position


def test_a_chat_template_names_the_message_with_the_unsupported_construct() -> None:
    template: list[ChatMessage] = [
        {"role": "system", "content": "You help {{ name }}."},
        {"role": "user", "content": "{{ question | upper }}"},
    ]
    with pytest.raises(PromptSyntaxError) as raised:
        render_template(template, {"name": "ada", "question": "why"})
    assert raised.value.message_index == 1
    assert "in message 1" in str(raised.value)


def test_a_fetched_prompt_says_whether_it_is_renderable() -> None:
    CLOCK[0] = 0.0
    seq = [
        httpx.Response(200, json=detail(1, "Hello {{ name | upper }}")),
        httpx.Response(200, json=detail(2, "Hello {{ name }}")),
    ]

    def handler(request: httpx.Request) -> httpx.Response:
        return seq.pop(0)

    c = client(handler)
    filtered = c.prompts.get("reply")
    assert filtered.is_renderable is False
    with pytest.raises(PromptSyntaxError):
        filtered.render({"name": "ada"})
    plain = c.prompts.get("reply", version=2)
    assert plain.is_renderable is True
    assert plain.render({"name": "ada"}) == "Hello ada"


@pytest.mark.anyio
async def test_async_prompts_cache_and_share_one_refresh() -> None:
    import asyncio

    CLOCK[0] = 0.0
    seen: list[httpx.Request] = []

    async def handler(request: httpx.Request) -> httpx.Response:
        seen.append(request)
        if len(seen) == 1:
            return httpx.Response(200, json=detail(), headers={"ETag": '"v1"'})
        return httpx.Response(304, headers={"ETag": '"v1"'})

    c = AsyncHyperion(
        base_url="https://h.example",
        api_key="k",
        project="p1",
        transport=httpx.MockTransport(handler),
        now=lambda: CLOCK[0],
    )
    first = await c.prompts.get("reply")
    assert first.version == 1
    CLOCK[0] = 60_000.0
    results = await asyncio.gather(c.prompts.get("reply"), c.prompts.get("reply"))
    assert all(prompt.version == 1 for prompt in results)
    await c.prompts.settled()
    assert len(seen) == 2
    assert seen[1].headers.get("If-None-Match") == '"v1"'

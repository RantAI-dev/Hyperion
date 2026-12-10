"""Test helper mirroring testing.ts: records requests and replays queued responses."""

from __future__ import annotations

import json
from typing import Any

import httpx


class RecordedCall:
    def __init__(self, method: str, url: str, headers: httpx.Headers, body: bytes | None) -> None:
        self.method = method
        self.url = url
        self.headers = headers
        self.body = body.decode() if body else None

    def json(self) -> Any:
        return json.loads(self.body) if self.body else None


def fake_transport(responses: list[Any]) -> tuple[list[RecordedCall], httpx.MockTransport]:
    calls: list[RecordedCall] = []
    queue = list(responses)

    def handler(request: httpx.Request) -> httpx.Response:
        body = request.content if request.content else None
        calls.append(RecordedCall(request.method, str(request.url), request.headers, body))
        if not queue:
            raise AssertionError("unexpected request")
        nxt = queue.pop(0)
        if isinstance(nxt, Exception):
            raise nxt
        return nxt  # httpx.Response

    transport = httpx.MockTransport(handler)
    return calls, transport


def fake_async_transport(responses: list[Any]) -> tuple[list[RecordedCall], httpx.MockTransport]:
    # httpx.MockTransport works for both sync and async (it is sync handler but AsyncClient can use it)
    return fake_transport(responses)


__all__ = ["RecordedCall", "fake_transport", "fake_async_transport"]

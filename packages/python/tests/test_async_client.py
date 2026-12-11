import httpx
import pytest

from hyperion import AsyncHyperion


@pytest.mark.anyio
async def test_async_publish_and_wait():
    seq = [
        httpx.Response(201, json={"version": {"version": 1}, "runs": [{"id": "r1"}]}),
        httpx.Response(200, json={"id": "r1", "status": "queued"}),
        httpx.Response(200, json={"id": "r1", "status": "succeeded"}),
    ]

    def handler(req):
        return seq.pop(0)

    c = AsyncHyperion(
        base_url="https://h.example",
        api_key="k",
        project="p1",
        transport=httpx.MockTransport(handler),
    )
    r = await c.targets.publish_version("bot", {"label": "x"})
    assert r["version"]["version"] == 1
    done = await c.runs.wait("r1", timeout_ms=5000, interval_ms=1)
    assert done["status"] == "succeeded"


@pytest.mark.anyio
async def test_async_paginate():
    seq = [
        httpx.Response(200, json={"data": [{"id": "a"}], "nextCursor": "c1"}),
        httpx.Response(200, json={"data": [{"id": "b"}], "nextCursor": None}),
    ]

    def handler(req):
        return seq.pop(0)

    c = AsyncHyperion(
        base_url="https://h.example",
        api_key="k",
        project="p1",
        transport=httpx.MockTransport(handler),
    )
    ids = [t["id"] async for t in c.targets.list()]
    assert ids == ["a", "b"]


@pytest.mark.anyio
async def test_async_users_list_and_get():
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

    c = AsyncHyperion(
        base_url="https://h.example",
        api_key="k",
        project="p1",
        transport=httpx.MockTransport(handler),
    )
    ids = [user["externalUserId"] async for user in c.users.list(sort="traces", q="user-", limit=2)]
    assert ids == ["user-a", "user-b"]
    assert "sort=traces" in urls[0]
    assert "q=user-" in urls[0]
    assert "cursor=c1" in urls[1]

    detail = await c.users.get("a b/c")
    assert detail["externalUserId"] == "user-a"
    assert urls[2].endswith("/v1/projects/p1/users/a%20b%2Fc")

import httpx

from hyperion.testing import fake_transport


def test_fake_transport_records_and_replays():
    calls, transport = fake_transport(
        [httpx.Response(200, json={"ok": True}), httpx.Response(200, json={"ok": 2})]
    )
    with httpx.Client(transport=transport, base_url="https://h.example") as c:
        assert c.get("/v1/x").json() == {"ok": True}
        assert c.post("/v1/y", json={"a": 1}).json() == {"ok": 2}
    assert len(calls) == 2
    assert calls[0].method == "GET"
    assert calls[1].method == "POST"
    assert calls[1].body == '{"a":1}'


def test_fake_transport_raises_on_unexpected():
    calls, transport = fake_transport([])
    with httpx.Client(transport=transport) as c:
        try:
            c.get("https://h.example/v1/x")
            raise AssertionError("unreachable")
        except AssertionError as e:
            assert "unexpected request" in str(e)

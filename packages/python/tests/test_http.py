"""Tests for Http mirroring http.test.ts."""

import httpx

from hyperion.http import Http, HyperionError, retry_delay_ms


def make_http(transport, max_retries=2):
    return Http(
        base_url="https://h.example/",
        api_key="hyp_sk_x",
        timeout=5.0,
        max_retries=max_retries,
        transport=transport,
    )


def json_response(body, status=200, headers=None):
    return httpx.Response(
        status,
        json=body,
        headers=headers or {"Content-Type": "application/json"},
    )


def test_retry_delay_honours_seconds_and_dates():
    assert retry_delay_ms(0, "3") == 3000
    assert retry_delay_ms(0, "999") == 20000
    # past date -> 0
    assert retry_delay_ms(0, "Wed, 21 Oct 2015 07:28:00 GMT") == 0
    # future date -> approx 5000
    import email.utils
    from datetime import datetime, timedelta, timezone

    future = datetime.now(timezone.utc) + timedelta(seconds=5)
    approx = retry_delay_ms(0, email.utils.format_datetime(future))
    assert 3000 < approx <= 5000


def test_retry_delay_backoff():
    assert retry_delay_ms(0, None, lambda: 0) == 125
    assert retry_delay_ms(2, None, lambda: 1) == 1000
    assert retry_delay_ms(30, "nonsense", lambda: 1) == 20000


def test_http_sends_auth_and_parses_json():
    calls = []

    def handler(req: httpx.Request):
        calls.append(req)
        assert req.headers["Authorization"] == "Bearer hyp_sk_x"
        assert req.headers["Content-Type"] == "application/json"
        assert req.headers["User-Agent"] == "hyperion-sdk-python/0.1.0"
        return json_response({"ok": True})

    http = make_http(httpx.MockTransport(handler))
    result = http.request("POST", "/v1/x", body={"a": 1}, query={"limit": 5, "skip": None})
    assert result == {"ok": True}
    assert str(calls[0].url) == "https://h.example/v1/x?limit=5"


def test_http_retries_get_on_503():
    seq = [
        httpx.Response(503, headers={"Retry-After": "0"}),
        json_response({"ok": 2}),
    ]

    def handler(req):
        return seq.pop(0)

    http = make_http(httpx.MockTransport(handler))
    assert http.request("GET", "/v1/x") == {"ok": 2}


def test_http_never_repeats_write_without_key():
    def handler(req):
        return httpx.Response(503)

    http = make_http(httpx.MockTransport(handler))
    try:
        http.request("POST", "/v1/x", body={})
        raise AssertionError("unreachable")
    except HyperionError as e:
        assert e.status == 503


def test_http_repeats_write_with_idempotency_key_same_key():
    seen = []
    seq = [
        httpx.Response(429, headers={"Retry-After": "0"}),
        json_response({}, status=201),
    ]

    def handler(req):
        seen.append(req.headers.get("Idempotency-Key"))
        return seq.pop(0)

    http = make_http(httpx.MockTransport(handler))
    http.request("POST", "/v1/x", body={}, idempotency_key="k1")
    assert seen == ["k1", "k1"]


def test_http_error_body_parsed():
    def handler(req):
        return json_response(
            {
                "error": {
                    "code": "budget_exceeded",
                    "message": "Over.",
                    "requestId": "r1",
                    "details": {"estimatedCostMicroUsd": 5},
                }
            },
            status=409,
        )

    http = make_http(httpx.MockTransport(handler))
    try:
        http.request("POST", "/v1/runs", body={})
        raise AssertionError("unreachable")
    except HyperionError as e:
        assert e.code == "budget_exceeded"
        assert e.request_id == "r1"
        assert e.details == {"estimatedCostMicroUsd": 5}


def test_http_error_field_errors():
    def handler(req):
        return json_response(
            {
                "error": {
                    "code": "invalid_request",
                    "message": "Bad.",
                    "requestId": "r2",
                    "errors": [
                        {"field": "/items/0/quantity", "code": "out_of_range", "message": "bad"}
                    ],
                }
            },
            status=400,
            headers={"Content-Type": "application/json", "X-Request-Id": "r2"},
        )

    http = make_http(httpx.MockTransport(handler))
    try:
        http.request("POST", "/v1/x", body={})
        raise AssertionError("unreachable")
    except HyperionError as e:
        assert e.field_errors == [
            {"field": "/items/0/quantity", "code": "out_of_range", "message": "bad"}
        ]
        assert e.request_id == "r2"


def test_http_network_failure_unavailable_after_retries():
    calls = [0]

    def handler(req):
        calls[0] += 1
        raise httpx.ConnectError("refused", request=req)

    http = make_http(httpx.MockTransport(handler))
    try:
        http.request("GET", "/v1/x")
        raise AssertionError("unreachable")
    except HyperionError as e:
        assert e.code == "unavailable"
        assert calls[0] == 3


def test_http_text_and_204():
    seq = [
        httpx.Response(200, text="key: x\n", headers={"Content-Type": "text/yaml"}),
        httpx.Response(204),
    ]

    def handler(req):
        return seq.pop(0)

    http = make_http(httpx.MockTransport(handler))
    assert http.request("GET", "/v1/source") == "key: x\n"
    assert http.request("DELETE", "/v1/x") is None


def test_http_requires_api_key():
    try:
        Http(base_url="https://h.example", api_key="")
        raise AssertionError("unreachable")
    except TypeError:
        pass

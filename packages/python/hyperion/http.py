"""HTTP layer mirroring packages/sdk/src/http.ts. Retries only 429/502/503/504 on GET or idempotent writes."""

from __future__ import annotations

import json
import random
import time
from collections.abc import Callable
from dataclasses import dataclass
from datetime import datetime, timezone
from email.utils import parsedate_to_datetime
from typing import Any, TypeVar

import httpx

from hyperion.__version__ import __version__

T = TypeVar("T")

RETRYABLE = frozenset({429, 502, 503, 504})
MAX_BACKOFF_MS = 20_000
USER_AGENT = f"hyperion-sdk-python/{__version__}"


@dataclass
class HttpResponse:
    """One response with the pieces a conditional request needs."""

    status: int
    etag: str | None
    body: Any


class HyperionError(Exception):
    """Failed API call. code is a row of error-codes.tsv."""

    def __init__(
        self,
        status: int,
        code: str,
        message: str,
        request_id: str | None = None,
        field_errors: list[dict[str, Any]] | None = None,
        details: dict[str, Any] | None = None,
    ) -> None:
        super().__init__(message)
        self.status = status
        self.code: Any = code
        self.message = message
        self.request_id = request_id
        self.field_errors = field_errors
        self.details = details

    def __repr__(self) -> str:  # pragma: no cover
        return f"HyperionError({self.status}, {self.code!r}, {self.message!r})"


def retry_delay_ms(
    attempt: int,
    retry_after: str | None,
    random_fn: Callable[[], float] = random.random,
) -> float:
    # Mirrors http.ts retryDelay exactly (ms, capped at 20s).
    if retry_after is not None:
        try:
            seconds = float(retry_after)
            if seconds >= 0:
                return min(seconds * 1000, MAX_BACKOFF_MS)
        except ValueError:
            pass
        try:
            dt = parsedate_to_datetime(retry_after)
            if dt is not None:
                now = datetime.now(timezone.utc)
                if dt.tzinfo is None:
                    dt = dt.replace(tzinfo=timezone.utc)
                delay = (dt - now).total_seconds() * 1000
                return min(max(delay, 0.0), MAX_BACKOFF_MS)
        except Exception:
            pass
    base = min(250 * (2**attempt), MAX_BACKOFF_MS)
    return base / 2 + random_fn() * (base / 2)


def _parse_error_response(response: httpx.Response) -> HyperionError:
    request_id = response.headers.get("X-Request-Id")
    try:
        body = response.json()
        err = body.get("error") if isinstance(body, dict) else None
        if isinstance(err, dict) and err.get("code"):
            return HyperionError(
                response.status_code,
                str(err["code"]),
                str(err.get("message") or err["code"]),
                err.get("requestId") or request_id,
                err.get("errors"),
                err.get("details"),
            )
    except Exception:
        pass
    code = "unavailable" if response.status_code >= 500 else "invalid_request"
    return HyperionError(
        response.status_code,
        code,
        f"Request failed with status {response.status_code}.",
        request_id,
    )


def _build_url(base_url: str, path: str, query: dict[str, Any] | None) -> str:
    url = f"{base_url}{path}"
    if query:
        items = [(str(k), str(v)) for k, v in query.items() if v is not None]
        if items:
            # httpx will encode, but we build manually for MockTransport visibility.
            from urllib.parse import urlencode

            sep = "&" if "?" in url else "?"
            url = f"{url}{sep}{urlencode(items)}"
    return url


def _prepare_body(
    body: Any | None,
    text: str | None,
    content_type: str | None,
) -> tuple[bytes | None, str | None]:
    if text is not None:
        return text.encode("utf-8"), content_type or "text/plain"
    if body is not None:
        return json.dumps(body, separators=(",", ":")).encode("utf-8"), "application/json"
    return None, None


class Http:
    """Sync HTTP client."""

    def __init__(
        self,
        base_url: str,
        api_key: str,
        timeout: float = 30.0,
        max_retries: int = 3,
        user_agent: str = USER_AGENT,
        transport: httpx.BaseTransport | None = None,
        client: httpx.Client | None = None,
    ) -> None:
        if not api_key:
            raise TypeError("Hyperion: apiKey is required.")
        self.base_url = base_url.rstrip("/")
        self.api_key = api_key
        self.timeout = timeout
        self.max_retries = max_retries
        self.user_agent = user_agent
        self._client = client or httpx.Client(
            timeout=timeout, transport=transport, follow_redirects=False
        )

    def request(
        self,
        method: str,
        path: str,
        *,
        query: dict[str, Any] | None = None,
        body: Any | None = None,
        text: str | None = None,
        content_type: str | None = None,
        idempotency_key: str | None = None,
        extra_headers: dict[str, str] | None = None,
    ) -> Any:
        return self.send(
            method,
            path,
            query=query,
            body=body,
            text=text,
            content_type=content_type,
            idempotency_key=idempotency_key,
            extra_headers=extra_headers,
        ).body

    def send(
        self,
        method: str,
        path: str,
        *,
        query: dict[str, Any] | None = None,
        body: Any | None = None,
        text: str | None = None,
        content_type: str | None = None,
        idempotency_key: str | None = None,
        extra_headers: dict[str, str] | None = None,
    ) -> HttpResponse:
        """The request with its status and `ETag`; a `304` is a result, not an error."""
        url = _build_url(self.base_url, path, query)
        body_bytes, ctype = _prepare_body(body, text, content_type)
        headers: dict[str, str] = {
            "Authorization": f"Bearer {self.api_key}",
            "Accept": "application/json",
            "User-Agent": self.user_agent,
        }
        if ctype:
            headers["Content-Type"] = ctype
        if idempotency_key:
            headers["Idempotency-Key"] = idempotency_key
        if extra_headers:
            headers.update(extra_headers)
        can_retry = method.upper() == "GET" or bool(idempotency_key)
        max_retries = self.max_retries if can_retry else 0
        for attempt in range(max_retries + 1):
            try:
                response = self._client.request(
                    method, url, headers=headers, content=body_bytes, timeout=self.timeout
                )
            except httpx.TimeoutException as exc:
                if attempt >= max_retries:
                    raise HyperionError(
                        0, "timeout", "The request timed out.", None, None, {"cause": str(exc)}
                    ) from exc
                time.sleep(retry_delay_ms(attempt, None) / 1000)
                continue
            except httpx.RequestError as exc:
                if attempt >= max_retries:
                    raise HyperionError(
                        0,
                        "unavailable",
                        "Could not reach the Hyperion server.",
                        None,
                        None,
                        {"cause": str(exc)},
                    ) from exc
                time.sleep(retry_delay_ms(attempt, None) / 1000)
                continue
            if response.status_code in RETRYABLE and attempt < max_retries:
                time.sleep(retry_delay_ms(attempt, response.headers.get("Retry-After")) / 1000)
                continue
            etag = response.headers.get("ETag")
            if response.status_code == 304:
                return HttpResponse(304, etag, None)
            if response.status_code >= 400:
                raise _parse_error_response(response)
            if response.status_code == 204:
                return HttpResponse(204, etag, None)
            ctype_header = response.headers.get("Content-Type", "")
            if "json" in ctype_header:
                return HttpResponse(response.status_code, etag, response.json())
            return HttpResponse(response.status_code, etag, response.text)
        # unreachable
        raise HyperionError(0, "unavailable", "Could not reach the Hyperion server.", None)


class AsyncHttp:
    """Async HTTP client."""

    def __init__(
        self,
        base_url: str,
        api_key: str,
        timeout: float = 30.0,
        max_retries: int = 3,
        user_agent: str = USER_AGENT,
        transport: httpx.AsyncBaseTransport | None = None,
        client: httpx.AsyncClient | None = None,
    ) -> None:
        if not api_key:
            raise TypeError("Hyperion: apiKey is required.")
        self.base_url = base_url.rstrip("/")
        self.api_key = api_key
        self.timeout = timeout
        self.max_retries = max_retries
        self.user_agent = user_agent
        self._client = client or httpx.AsyncClient(
            timeout=timeout, transport=transport, follow_redirects=False
        )

    async def request(
        self,
        method: str,
        path: str,
        *,
        query: dict[str, Any] | None = None,
        body: Any | None = None,
        text: str | None = None,
        content_type: str | None = None,
        idempotency_key: str | None = None,
        extra_headers: dict[str, str] | None = None,
    ) -> Any:
        return (
            await self.send(
                method,
                path,
                query=query,
                body=body,
                text=text,
                content_type=content_type,
                idempotency_key=idempotency_key,
                extra_headers=extra_headers,
            )
        ).body

    async def send(
        self,
        method: str,
        path: str,
        *,
        query: dict[str, Any] | None = None,
        body: Any | None = None,
        text: str | None = None,
        content_type: str | None = None,
        idempotency_key: str | None = None,
        extra_headers: dict[str, str] | None = None,
    ) -> HttpResponse:
        """The request with its status and `ETag`; a `304` is a result, not an error."""
        import asyncio

        url = _build_url(self.base_url, path, query)
        body_bytes, ctype = _prepare_body(body, text, content_type)
        headers: dict[str, str] = {
            "Authorization": f"Bearer {self.api_key}",
            "Accept": "application/json",
            "User-Agent": self.user_agent,
        }
        if ctype:
            headers["Content-Type"] = ctype
        if idempotency_key:
            headers["Idempotency-Key"] = idempotency_key
        if extra_headers:
            headers.update(extra_headers)
        can_retry = method.upper() == "GET" or bool(idempotency_key)
        max_retries = self.max_retries if can_retry else 0
        for attempt in range(max_retries + 1):
            try:
                response = await self._client.request(
                    method, url, headers=headers, content=body_bytes, timeout=self.timeout
                )
            except httpx.TimeoutException as exc:
                if attempt >= max_retries:
                    raise HyperionError(
                        0, "timeout", "The request timed out.", None, None, {"cause": str(exc)}
                    ) from exc
                await asyncio.sleep(retry_delay_ms(attempt, None) / 1000)
                continue
            except httpx.RequestError as exc:
                if attempt >= max_retries:
                    raise HyperionError(
                        0,
                        "unavailable",
                        "Could not reach the Hyperion server.",
                        None,
                        None,
                        {"cause": str(exc)},
                    ) from exc
                await asyncio.sleep(retry_delay_ms(attempt, None) / 1000)
                continue
            if response.status_code in RETRYABLE and attempt < max_retries:
                await asyncio.sleep(
                    retry_delay_ms(attempt, response.headers.get("Retry-After")) / 1000
                )
                continue
            etag = response.headers.get("ETag")
            if response.status_code == 304:
                return HttpResponse(304, etag, None)
            if response.status_code >= 400:
                raise _parse_error_response(response)
            if response.status_code == 204:
                return HttpResponse(204, etag, None)
            ctype_header = response.headers.get("Content-Type", "")
            if "json" in ctype_header:
                return HttpResponse(response.status_code, etag, response.json())
            return HttpResponse(response.status_code, etag, response.text)
        raise HyperionError(0, "unavailable", "Could not reach the Hyperion server.", None)


def sleep(seconds: float) -> None:
    time.sleep(seconds)


async def asleep(seconds: float) -> None:
    import asyncio

    await asyncio.sleep(seconds)

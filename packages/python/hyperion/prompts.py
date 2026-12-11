"""Prompt delivery: fetch the version a label points at, cache it, and render it.

``client.prompts.get("support-reply")`` returns the version the ``production`` label points at.
The cache is per client instance: a fresh entry answers without a request, an expired one answers at
once and refreshes in the background once (with ``If-None-Match``), and concurrent callers share that
refresh. When the fetch fails, an entry that was served before is returned; with no entry the
caller's ``fallback`` is used, and with neither the :class:`HyperionError` is raised.
"""

from __future__ import annotations

import asyncio
import json
import re
import threading
import time
from collections.abc import Callable
from dataclasses import dataclass
from typing import Any
from urllib.parse import quote

from hyperion.http import AsyncHttp, Http, HyperionError
from hyperion.types.suites import ChatMessage

PromptTemplate = str | list[ChatMessage]

DEFAULT_CACHE_TTL_MS = 60_000.0

_VARIABLE = re.compile(r"\{\{\s*([A-Za-z0-9_]+(?:\.[A-Za-z0-9_]+)*)\s*\}\}")

_MISSING = object()


class PromptError(Exception):
    """A template that names a variable the caller did not pass, or reaches outside the object."""


class Prompt:
    """A prompt version ready to use.

    ``version`` is ``None`` and ``is_fallback`` is ``True`` when this is the caller's fallback
    rather than a fetched version.
    """

    def __init__(
        self,
        key: str,
        version: int | None,
        template: PromptTemplate,
        config: dict[str, Any],
        variables: list[str],
        is_fallback: bool,
    ) -> None:
        self.key = key
        self.version = version
        self.template = template
        self.config = config
        self.variables = variables
        self.is_fallback = is_fallback

    def render(self, variables: dict[str, Any] | None = None) -> str | list[ChatMessage]:
        """Renders the template; keeps a chat template's roles."""
        return render_template(self.template, variables or {})

    def __repr__(self) -> str:  # pragma: no cover
        return (
            f"Prompt(key={self.key!r}, version={self.version!r}, is_fallback={self.is_fallback!r})"
        )


@dataclass
class _Entry:
    version: int
    template: PromptTemplate
    config: dict[str, Any]
    variables: list[str]
    etag: str | None
    fresh_until: float

    def prompt(self, key: str) -> Prompt:
        return Prompt(
            key=key,
            version=self.version,
            template=self.template,
            config=self.config,
            variables=self.variables,
            is_fallback=False,
        )


def _seg(value: str) -> str:
    return quote(value, safe="")


def _cache_key(project: str, key: str, version: int | None, label: str) -> str:
    return json.dumps([project, key, version, None if version is not None else label])


def _query(version: int | None, label: str) -> dict[str, Any]:
    return {"version": version} if version is not None else {"label": label}


def _entry(body: Any, key: str, etag: str | None, fresh_until: float) -> _Entry:
    detail = body or {}
    versions = detail.get("versions") or []
    if not versions:
        raise HyperionError(404, "not_found", f'The prompt "{key}" has no version.')
    resolved = versions[0]
    config = dict(resolved.get("params") or {})
    if resolved.get("model") is not None:
        config["model"] = resolved["model"]
    template = resolved.get("template")
    variables = resolved.get("variables")
    if variables is None:
        variables = scan_variables(template)
    return _Entry(
        version=resolved["version"],
        template=template,
        config=config,
        variables=list(variables),
        etag=etag,
        fresh_until=fresh_until,
    )


def render_template(template: PromptTemplate, variables: dict[str, Any]) -> str | list[ChatMessage]:
    """Renders a text template to a string and a chat template to messages, keeping each role.

    Variable syntax is ``{{ name }}`` or ``{{ a.b }}``, the subset the prompt editor scans. A
    variable that is missing is an error that names it, as the server's own renderer does.
    """
    if isinstance(template, str):
        return _render_text(template, variables)
    return [
        {**message, "content": _render_text(message["content"], variables)} for message in template
    ]


def _render_text(template: str, variables: dict[str, Any]) -> str:
    def replace(match: re.Match[str]) -> str:
        expression = match.group(1)
        value = _lookup(variables, expression)
        if value is _MISSING:
            raise PromptError(f'The prompt variable "{expression}" is not set.')
        return _format(value)

    return _VARIABLE.sub(replace, template)


def _lookup(variables: dict[str, Any], expression: str) -> Any:
    current: Any = variables
    for part in expression.split("."):
        if isinstance(current, dict) and part in current:
            current = current[part]
        elif isinstance(current, list) and part.isdigit() and int(part) < len(current):
            current = current[int(part)]
        else:
            return _MISSING
    return current


def _format(value: Any) -> str:
    """A null renders as nothing, a boolean JSON-style, and an object or list as JSON."""
    if value is None:
        return ""
    if isinstance(value, str):
        return value
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, int | float):
        return str(value)
    return json.dumps(value)


def scan_variables(template: PromptTemplate) -> list[str]:
    """The ``{{ name }}`` variables a template interpolates, deduplicated and sorted.

    Used only for a fallback template, which never came from the server.
    """
    texts = [template] if isinstance(template, str) else [m["content"] for m in template]
    names: set[str] = set()
    for text in texts:
        for match in _VARIABLE.finditer(text):
            expression = match.group(1)
            if "." not in expression:
                names.add(expression)
    return sorted(names)


def _fallback_prompt(key: str, fallback: dict[str, Any]) -> Prompt:
    if "template" not in fallback:
        raise TypeError('Hyperion: the prompt fallback needs a "template".')
    template = fallback["template"]
    return Prompt(
        key=key,
        version=None,
        template=template,
        config=dict(fallback.get("config") or {}),
        variables=scan_variables(template),
        is_fallback=True,
    )


class Prompts:
    """Prompt fetching and its cache, for one sync client instance."""

    def __init__(
        self,
        http: Http,
        project_path: Callable[[str], str],
        project_key: Callable[[], str],
        now: Callable[[], float] | None = None,
    ) -> None:
        self._http = http
        self._project_path = project_path
        self._project_key = project_key
        self._now = now or (lambda: time.monotonic() * 1000.0)
        self._cache: dict[str, _Entry] = {}
        self._refreshing: dict[str, threading.Thread] = {}
        self._lock = threading.Lock()

    def get(
        self,
        key: str,
        *,
        label: str = "production",
        version: int | None = None,
        cache_ttl_ms: float = DEFAULT_CACHE_TTL_MS,
        fallback: dict[str, Any] | None = None,
    ) -> Prompt:
        cache_key = _cache_key(self._project_key(), key, version, label)
        with self._lock:
            entry = self._cache.get(cache_key)
        if entry is not None:
            if self._now() < entry.fresh_until:
                return entry.prompt(key)
            self._start_refresh(cache_key, key, version, label, cache_ttl_ms, entry)
            return entry.prompt(key)
        try:
            loaded = self._load(key, version, label, None, cache_ttl_ms)
            if loaded is None:  # pragma: no cover - a 304 needs a validator we did not send
                raise HyperionError(
                    304, "invalid_request", "The server answered 304 to an unconditional request."
                )
            with self._lock:
                self._cache[cache_key] = loaded
            return loaded.prompt(key)
        except HyperionError:
            if fallback is not None:
                return _fallback_prompt(key, fallback)
            raise

    def settled(self) -> None:
        """Waits for every background refresh, for a shutdown hook or a test."""
        while True:
            with self._lock:
                threads = list(self._refreshing.values())
            if not threads:
                return
            for thread in threads:
                thread.join()

    def _load(
        self,
        key: str,
        version: int | None,
        label: str,
        etag: str | None,
        ttl: float,
    ) -> _Entry | None:
        extra = {"If-None-Match": etag} if etag else None
        response = self._http.send(
            "GET",
            self._project_path(f"/prompts/{_seg(key)}"),
            query=_query(version, label),
            extra_headers=extra,
        )
        if response.status == 304:
            return None
        return _entry(response.body, key, response.etag, self._now() + ttl)

    def _start_refresh(
        self,
        cache_key: str,
        key: str,
        version: int | None,
        label: str,
        ttl: float,
        entry: _Entry,
    ) -> None:
        with self._lock:
            if cache_key in self._refreshing:
                return
            thread = threading.Thread(
                target=self._refresh,
                args=(cache_key, key, version, label, ttl, entry),
                name="hyperion-prompt-refresh",
                daemon=True,
            )
            self._refreshing[cache_key] = thread
        thread.start()

    def _refresh(
        self,
        cache_key: str,
        key: str,
        version: int | None,
        label: str,
        ttl: float,
        entry: _Entry,
    ) -> None:
        try:
            loaded = self._load(key, version, label, entry.etag, ttl)
            with self._lock:
                if loaded is None:
                    entry.fresh_until = self._now() + ttl
                else:
                    self._cache[cache_key] = loaded
        except Exception:
            # Keep the stale entry: a prompt that was served before should survive an outage.
            pass
        finally:
            with self._lock:
                self._refreshing.pop(cache_key, None)


class AsyncPrompts:
    """Prompt fetching and its cache, for one async client instance."""

    def __init__(
        self,
        http: AsyncHttp,
        project_path: Callable[[str], str],
        project_key: Callable[[], str],
        now: Callable[[], float] | None = None,
    ) -> None:
        self._http = http
        self._project_path = project_path
        self._project_key = project_key
        self._now = now or (lambda: time.monotonic() * 1000.0)
        self._cache: dict[str, _Entry] = {}
        self._refreshing: dict[str, asyncio.Task[None]] = {}

    async def get(
        self,
        key: str,
        *,
        label: str = "production",
        version: int | None = None,
        cache_ttl_ms: float = DEFAULT_CACHE_TTL_MS,
        fallback: dict[str, Any] | None = None,
    ) -> Prompt:
        cache_key = _cache_key(self._project_key(), key, version, label)
        entry = self._cache.get(cache_key)
        if entry is not None:
            if self._now() < entry.fresh_until:
                return entry.prompt(key)
            self._start_refresh(cache_key, key, version, label, cache_ttl_ms, entry)
            return entry.prompt(key)
        try:
            loaded = await self._load(key, version, label, None, cache_ttl_ms)
            if loaded is None:  # pragma: no cover - a 304 needs a validator we did not send
                raise HyperionError(
                    304, "invalid_request", "The server answered 304 to an unconditional request."
                )
            self._cache[cache_key] = loaded
            return loaded.prompt(key)
        except HyperionError:
            if fallback is not None:
                return _fallback_prompt(key, fallback)
            raise

    async def settled(self) -> None:
        """Waits for every background refresh, for a shutdown hook or a test."""
        while self._refreshing:
            await asyncio.gather(*list(self._refreshing.values()), return_exceptions=True)

    async def _load(
        self,
        key: str,
        version: int | None,
        label: str,
        etag: str | None,
        ttl: float,
    ) -> _Entry | None:
        extra = {"If-None-Match": etag} if etag else None
        response = await self._http.send(
            "GET",
            self._project_path(f"/prompts/{_seg(key)}"),
            query=_query(version, label),
            extra_headers=extra,
        )
        if response.status == 304:
            return None
        return _entry(response.body, key, response.etag, self._now() + ttl)

    def _start_refresh(
        self,
        cache_key: str,
        key: str,
        version: int | None,
        label: str,
        ttl: float,
        entry: _Entry,
    ) -> None:
        if cache_key in self._refreshing:
            return
        task = asyncio.create_task(self._refresh(cache_key, key, version, label, ttl, entry))
        self._refreshing[cache_key] = task

    async def _refresh(
        self,
        cache_key: str,
        key: str,
        version: int | None,
        label: str,
        ttl: float,
        entry: _Entry,
    ) -> None:
        try:
            loaded = await self._load(key, version, label, entry.etag, ttl)
            if loaded is None:
                entry.fresh_until = self._now() + ttl
            else:
                self._cache[cache_key] = loaded
        except Exception:
            # Keep the stale entry: a prompt that was served before should survive an outage.
            pass
        finally:
            self._refreshing.pop(cache_key, None)


__all__ = [
    "DEFAULT_CACHE_TTL_MS",
    "AsyncPrompts",
    "Prompt",
    "PromptError",
    "PromptTemplate",
    "Prompts",
    "render_template",
    "scan_variables",
]

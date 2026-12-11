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

_VARIABLE = re.compile(r"\{\{\s*([A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)*)\s*\}\}")

_SIMPLE_EXPRESSION = re.compile(r"^[A-Za-z_][A-Za-z0-9_]*(?:\.[A-Za-z_][A-Za-z0-9_]*)*$")

_MISSING = object()


class PromptError(Exception):
    """A template that names a variable the caller did not pass, or reaches outside the object."""


class PromptSyntaxError(PromptError):
    """A template that uses Jinja syntax the SDK does not render.

    ``construct`` and ``position`` (0-based, inside the text or message) say what and where; render
    the prompt on the server (the playground) or with a Jinja engine instead.
    """

    def __init__(self, construct: str, position: int, message_index: int | None = None) -> None:
        where = "" if message_index is None else f" in message {message_index}"
        super().__init__(
            f'Unsupported prompt template syntax "{construct}" at position {position}{where}. '
            "Render it on the server (the playground) or with a Jinja engine."
        )
        self.construct = construct
        self.position = position
        self.message_index = message_index


class Prompt:
    """A prompt version ready to use.

    ``version`` is ``None`` and ``is_fallback`` is ``True`` when this is the caller's fallback
    rather than a fetched version. ``is_renderable`` is ``False`` when the template uses syntax
    :meth:`render` does not support; ``template`` still holds it.
    """

    def __init__(
        self,
        key: str,
        version: int | None,
        template: PromptTemplate,
        config: dict[str, Any],
        variables: list[str],
        is_fallback: bool,
        is_renderable: bool,
    ) -> None:
        self.key = key
        self.version = version
        self.template = template
        self.config = config
        self.variables = variables
        self.is_fallback = is_fallback
        self.is_renderable = is_renderable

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
    is_renderable: bool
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
            is_renderable=self.is_renderable,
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
        is_renderable=scan_template(template).problem is None,
        etag=etag,
        fresh_until=fresh_until,
    )


def render_template(template: PromptTemplate, variables: dict[str, Any]) -> str | list[ChatMessage]:
    """Renders a text template to a string and a chat template to messages, keeping each role.

    The supported syntax is exactly ``{{ name }}`` and ``{{ a.b }}``, with optional inner whitespace.
    Anything else (a ``{% %}`` block, a ``|`` filter, ``{{-``/``-}}`` whitespace control, indexing, a
    ``{# #}`` comment or any other expression) raises :class:`PromptSyntaxError` instead of
    returning the text unchanged. A variable that is missing is a :class:`PromptError` that names
    it, as the server's own renderer does.
    """
    problem = scan_template(template).problem
    if problem is not None:
        raise PromptSyntaxError(*problem)
    if isinstance(template, str):
        return _render_text(template, variables)
    return [
        {**message, "content": _render_text(message["content"], variables)} for message in template
    ]


@dataclass
class _Scan:
    variables: list[str]
    problem: tuple[str, int, int | None] | None


def scan_template(template: PromptTemplate) -> _Scan:
    """The variables the template interpolates, and the first construct the SDK cannot render."""
    texts = [template] if isinstance(template, str) else [m["content"] for m in template]
    variables: list[str] = []
    for index, text in enumerate(texts):
        problem = _scan_text(text, None if isinstance(template, str) else index)
        if problem is not None:
            return _Scan(variables, problem)
        variables.extend(_simple_expressions(text))
    return _Scan(variables, None)


def _scan_text(text: str, message_index: int | None) -> tuple[str, int, int | None] | None:
    cursor = 0
    while cursor < len(text):
        brace = text.find("{", cursor)
        if brace == -1:
            return None
        opener = text[brace : brace + 2]
        if opener == "{%":
            return ("{% block", brace, message_index)
        if opener == "{#":
            return ("{# comment", brace, message_index)
        if opener != "{{":
            cursor = brace + 1
            continue
        if text.startswith("{{-", brace):
            return ("{{- whitespace control", brace, message_index)
        close = text.find("}}", brace + 2)
        if close == -1:
            return ("unclosed {{", brace, message_index)
        raw = text[brace + 2 : close]
        if raw.endswith("-"):
            return ("-}} whitespace control", close - 1, message_index)
        expression = raw.strip()
        if not expression:
            return ("empty expression", brace, message_index)
        if not _SIMPLE_EXPRESSION.match(expression):
            pipe = raw.find("|")
            if pipe != -1:
                return ("| filter", brace + 2 + pipe, message_index)
            bracket = min(
                (index for index in (raw.find("["), raw.find("]")) if index != -1),
                default=-1,
            )
            if bracket != -1:
                return ("[…] indexing", brace + 2 + bracket, message_index)
            return ("expression", brace, message_index)
        cursor = close + 2
    return None


def _simple_expressions(text: str) -> list[str]:
    return [match.group(1) for match in _VARIABLE.finditer(text)]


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
        else:
            return _MISSING
    return current


def _format(value: Any) -> str:
    """A value interpolated into text, as ``template.rs`` prints it.

    A null is nothing, a boolean is ``true``/``false``, a string is itself, and a number, list or
    object uses the container form below.
    """
    if value is None:
        return ""
    if isinstance(value, bool):
        return "true" if value else "false"
    if isinstance(value, str):
        return value
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        return _format_float(value)
    return _repr_value(value)


def _repr_value(value: Any) -> str:
    """Python-style ``repr`` for a list or object, which is how the server prints one."""
    if value is None:
        return "''"
    if isinstance(value, bool):
        return "True" if value else "False"
    if isinstance(value, str):
        return _repr_string(value)
    if isinstance(value, int):
        return str(value)
    if isinstance(value, float):
        return _format_float(value)
    if isinstance(value, list):
        return "[" + ", ".join(_repr_value(item) for item in value) + "]"
    if isinstance(value, dict):
        entries = ", ".join(
            f"{_repr_string(str(key))}: {_repr_value(value[key])}" for key in sorted(value)
        )
        return "{" + entries + "}"
    return str(value)


def _repr_string(value: str) -> str:
    escaped = (
        value.replace("\\", "\\\\").replace("\n", "\\n").replace("\r", "\\r").replace("\t", "\\t")
    )
    if "'" in escaped and '"' not in escaped:
        return f'"{escaped}"'
    return "'" + escaped.replace("'", "\\'") + "'"


def _format_float(value: float) -> str:
    """Rust's float display never uses exponent notation; a whole float keeps its ``.0``."""
    return _expand_exponent(repr(value))


_EXPONENT = re.compile(r"^(-?)(\d+)(?:\.(\d+))?[eE]([+-]?\d+)$")


def _expand_exponent(raw: str) -> str:
    match = _EXPONENT.match(raw)
    if match is None:
        return raw
    sign = match.group(1) or ""
    whole = match.group(2) or ""
    fraction = match.group(3) or ""
    exponent = int(match.group(4) or "0")
    digits = whole + fraction
    point = len(whole) + exponent
    if point <= 0:
        return f"{sign}0.{'0' * -point}{digits}"
    if point >= len(digits):
        return f"{sign}{digits}{'0' * (point - len(digits))}.0"
    return f"{sign}{digits[:point]}.{digits[point:]}"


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
        is_renderable=scan_template(template).problem is None,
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
    "PromptSyntaxError",
    "PromptTemplate",
    "Prompts",
    "render_template",
    "scan_variables",
]

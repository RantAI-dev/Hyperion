"""Hyperion Python SDK - twin of @hyperion/sdk."""

import importlib

from hyperion import http as http  # noqa: F401
from hyperion.__version__ import __version__
from hyperion.async_client import AsyncHyperion
from hyperion.client import Hyperion
from hyperion.embed import sign_embed_token
from hyperion.error_codes import ERROR_CODES, ErrorCode
from hyperion.http import AsyncHttp, Http, HyperionError, retry_delay_ms
from hyperion.prompts import (
    Prompt,
    PromptError,
    PromptSyntaxError,
    render_template,
    scan_variables,
)


def _lazy_otel(name: str):  # type: ignore[no-untyped-def]
    mod = importlib.import_module("hyperion.otel")
    return getattr(mod, name)


def __getattr__(name: str):  # type: ignore[no-untyped-def]
    if name in ("HyperionAttributes", "otlp_exporter_config", "configure_tracing"):
        return _lazy_otel(name)
    raise AttributeError(name)


__all__ = [
    "__version__",
    "Hyperion",
    "AsyncHyperion",
    "HyperionError",
    "Http",
    "AsyncHttp",
    "retry_delay_ms",
    "sign_embed_token",
    "ErrorCode",
    "ERROR_CODES",
    "Prompt",
    "PromptError",
    "PromptSyntaxError",
    "render_template",
    "scan_variables",
    "http",
]

# Ensure `hyperion.testing` is importable without OTEL
from hyperion import testing  # noqa: F401,E402

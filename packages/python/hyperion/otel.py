"""OpenTelemetry integration (optional extra)."""

from __future__ import annotations

from typing import Any


# Keep stdlib-only at import time; OTEL imports are lazy.
class HyperionAttributes:
    target_key = "hyperion.target.key"
    target_version = "hyperion.target.version"
    session_id = "hyperion.session.id"
    user_id = "hyperion.user.id"
    environment = "hyperion.environment"
    tags = "hyperion.tags"
    input = "hyperion.input"
    output = "hyperion.output"
    cost_micro_usd = "hyperion.cost_micro_usd"
    prompt_key = "hyperion.prompt.key"
    prompt_version = "hyperion.prompt.version"

    # camelCase aliases mirroring otel.ts export names
    targetKey = "hyperion.target.key"
    targetVersion = "hyperion.target.version"
    sessionId = "hyperion.session.id"
    userId = "hyperion.user.id"
    promptKey = "hyperion.prompt.key"
    promptVersion = "hyperion.prompt.version"
    # environment, tags, input, output, costMicroUsd are same


HyperionAttributes = HyperionAttributes()  # type: ignore[misc]


def otlp_exporter_config(base_url: str, api_key: str) -> dict[str, Any]:
    return {
        "url": f"{base_url.rstrip('/')}/otlp/v1/traces",
        "headers": {"Authorization": f"Bearer {api_key}"},
    }


def configure_tracing(
    base_url: str | None = None,
    api_key: str | None = None,
    service_name: str = "hyperion",
) -> None:
    import os

    url = base_url or os.getenv("HYPERION_URL")
    key = api_key or os.getenv("HYPERION_API_KEY")
    if not url or not key:
        raise TypeError("configure_tracing requires base_url and api_key (or env).")
    try:
        from opentelemetry import trace  # type: ignore[import]
        from opentelemetry.exporter.otlp.proto.http.trace_exporter import (
            OTLPSpanExporter,  # type: ignore[import]
        )
        from opentelemetry.sdk.resources import Resource  # type: ignore[import]
        from opentelemetry.sdk.trace import TracerProvider  # type: ignore[import]
        from opentelemetry.sdk.trace.export import BatchSpanProcessor  # type: ignore[import]
    except ImportError as exc:  # pragma: no cover
        raise ImportError(
            "tracing needs the otel extra; install it with "
            '`pip install "hyperion-sdk[otel] @ git+https://github.com/RantAI-dev/Hyperion.git'
            '@v0.1.0#subdirectory=packages/python"` (hyperion-sdk on PyPI is an unrelated project)'
        ) from exc
    cfg = otlp_exporter_config(url, key)
    exporter = OTLPSpanExporter(endpoint=cfg["url"], headers=cfg["headers"])
    provider = TracerProvider(resource=Resource({"service.name": service_name}))
    provider.add_span_processor(BatchSpanProcessor(exporter))
    trace.set_tracer_provider(provider)


__all__ = ["HyperionAttributes", "otlp_exporter_config", "configure_tracing"]

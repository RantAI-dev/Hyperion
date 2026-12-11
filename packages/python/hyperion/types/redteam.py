"""Redteam types."""

from __future__ import annotations

from typing import Any

from typing_extensions import NotRequired, TypedDict

from hyperion.types.common import Id, Instant, RunStatus, Severity


class RedteamCatalog(TypedDict):
    plugins: list[Any]
    strategies: list[Any]
    languages: list[Any]


class RedteamFinding(TypedDict):
    id: Id
    scanId: Id
    trialId: Id | None
    plugin: str
    strategy: str
    language: str
    severity: Severity
    summary: str
    createdAt: Instant


class RedteamScan(TypedDict):
    id: Id
    projectId: Id
    targetId: Id
    config: dict[str, Any]
    status: RunStatus
    suiteId: Id | None
    runId: Id | None
    findingsCount: int
    createdAt: Instant
    findings: NotRequired[list[RedteamFinding]]

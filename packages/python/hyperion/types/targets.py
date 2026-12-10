"""Target types."""

from __future__ import annotations

from typing import Any

from typing_extensions import TypedDict

from hyperion.types.common import Id, Instant, RunStatus, TargetKind


class TargetVersion(TypedDict):
    id: Id
    targetId: Id
    version: int
    label: str
    model: str | None
    promptRevisions: dict[str, int]
    toolSet: Any
    kbSnapshotHash: str | None
    changeKinds: list[str]
    metadata: dict[str, Any]
    publishedAt: Instant


class Target(TypedDict):
    id: Id
    projectId: Id
    key: str
    name: str
    description: str
    kind: TargetKind
    config: dict[str, Any]
    isRedteamAllowed: bool
    isArchived: bool
    createdAt: Instant
    updatedAt: Instant
    latestVersion: TargetVersion | None


class VersionRunQuality(TypedDict):
    runId: Id
    suiteId: Id
    suiteKey: str
    status: RunStatus
    passRate: float | None
    ciLow: float | None
    ciHigh: float | None
    costMicroUsd: int | None
    isCostPartial: bool
    latencyP95Ms: int | None
    regressed: int
    improved: int
    gateIsPassed: bool | None


class VersionQuality(TypedDict):
    version: TargetVersion
    runs: list[VersionRunQuality]

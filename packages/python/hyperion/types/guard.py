"""Guard types."""

from __future__ import annotations

from typing import Literal

from typing_extensions import TypedDict

from hyperion.types.common import Id, Instant, OnFail, Phase
from hyperion.types.suites import Assertion


class GuardPolicy(TypedDict):
    id: Id
    projectId: Id
    key: str
    name: str
    stage: Phase
    checks: list[Assertion]
    redactKinds: list[str]
    onFail: OnFail
    isEnabled: bool
    createdAt: Instant
    updatedAt: Instant


class GuardViolation(TypedDict):
    metric: str
    reason: str


class GuardDecision(TypedDict):
    decision: Literal["allow", "block", "flag"]
    text: str
    violations: list[GuardViolation]
    latencyMs: int

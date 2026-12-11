"""Suite types."""

from __future__ import annotations

from typing import Any, Literal

from typing_extensions import TypedDict

from hyperion.types.common import Id, Instant, SuiteLevel


class Assertion(TypedDict, total=False):
    type: str
    metric: str
    threshold: float
    negate: bool
    value: Any
    text: str


class ChatMessage(TypedDict):
    role: Literal["system", "user", "assistant", "tool"]
    content: str


class SimulateSpec(TypedDict, total=False):
    persona: str
    goal: str
    maxTurns: int
    openingMessage: str | None
    language: str | None


class CaseSpec(TypedDict, total=False):
    key: str
    description: str | None
    input: Any
    simulate: SimulateSpec | None
    vars: dict[str, Any]
    expected: str | None
    context: list[str]
    assert_: list[Assertion]
    tags: list[str]
    policy: Literal["default", "required"]
    trials: int | None
    sourceTraceId: str | None


class GateSpec(TypedDict, total=False):
    minPassRate: float | None
    maxRegressions: int | None
    requireRequiredCases: bool
    maxCostMicroUsd: int | None
    maxLatencyP95Ms: int | None
    minMetrics: dict[str, float]
    # Pass even when the comparison lists template changes (off by default).
    allowTemplateChanges: bool


class Suite(TypedDict):
    id: Id
    orgId: Id | None
    projectId: Id | None
    targetId: Id | None
    parentSuiteId: Id | None
    level: SuiteLevel
    key: str
    name: str
    description: str
    defaults: dict[str, Any]
    triggers: list[str]
    gate: GateSpec
    isAutoAttached: bool
    source: Literal["ui", "code"]
    revision: int
    isArchived: bool
    caseCount: int
    createdAt: Instant
    updatedAt: Instant


class Case(TypedDict):
    id: Id
    suiteId: Id
    key: str
    spec: CaseSpec
    policy: Literal["default", "required"]
    position: int
    sourceTraceId: str | None
    isArchived: bool
    createdAt: Instant
    updatedAt: Instant


class CaseOrigin(TypedDict):
    caseId: Id
    caseKey: str
    suiteId: Id
    suiteKey: str
    suiteName: str
    level: SuiteLevel
    policy: Literal["default", "required"]
    isOptedOut: bool
    optOutReason: str | None


class ResolvedSuite(TypedDict):
    spec: dict[str, Any]
    origins: list[CaseOrigin]


class SuiteDetail(Suite):
    cases: list[Case]
    parentChain: list[dict[str, Any]]

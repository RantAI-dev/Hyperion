"""Run types."""

from __future__ import annotations

from typing import Any, Literal

from typing_extensions import NotRequired, TypedDict

from hyperion.types.common import CaseChange, Id, Instant, RunStatus


class RunSummary(TypedDict):
    cases: int
    casesPassed: int
    trials: int
    trialsPassed: int
    passRate: float
    ciLow: float
    ciHigh: float
    errors: int
    costMicroUsd: int | None
    isCostPartial: bool
    latencyP50Ms: int
    latencyP95Ms: int
    metricMeans: list[list[Any]]


class GateReason(TypedDict):
    code: str
    message: str


class GateResult(TypedDict):
    isPassed: bool
    reasons: list[GateReason]


class CaseComparison(TypedDict):
    caseKey: str
    change: CaseChange
    basePassRate: float | None
    headPassRate: float | None
    delta: float | None
    isSignificant: bool
    metricDeltas: list[list[Any]]


class ComparisonReport(TypedDict, total=False):
    cases: list[CaseComparison]
    regressed: int
    improved: int
    unchanged: int
    added: int
    removed: int
    passRateDelta: float
    costDeltaMicroUsd: int | None
    latencyP95DeltaMs: int
    metricDeltas: list[list[Any]]
    baseRunId: Id
    headRunId: Id


class ApiErrorBody(TypedDict):
    code: str
    message: str
    requestId: str
    errors: NotRequired[list[dict[str, Any]]]
    details: NotRequired[dict[str, Any]]


class Run(TypedDict):
    id: Id
    projectId: Id
    suiteId: Id
    targetId: Id
    targetVersionId: Id | None
    status: RunStatus
    trigger: str
    summary: RunSummary | None
    gateResult: GateResult | None
    baselineRunId: Id | None
    comparison: ComparisonReport | None
    error: ApiErrorBody | None
    progressDone: int
    progressTotal: int
    costMicroUsd: int | None
    isCostPartial: bool
    estimatedCostMicroUsd: int | None
    budgetMicroUsd: int | None
    isRedteam: bool
    startedAt: Instant | None
    finishedAt: Instant | None
    createdAt: Instant
    suite: dict[str, str]
    target: dict[str, str]
    targetVersion: dict[str, Any] | None


class ToolCall(TypedDict):
    name: str
    arguments: Any


class ConversationMessage(TypedDict):
    role: Literal["system", "user", "assistant", "tool"]
    text: str
    toolCalls: list[ToolCall]


ConversationEnd = Literal["goal_met", "gave_up", "max_turns"]


class TargetOutput(TypedDict):
    text: str
    toolCalls: list[ToolCall]
    retrievedContext: list[str]
    latencyMs: int
    tokens: dict[str, int]
    costMicroUsd: int | None
    raw: Any
    traceId: str | None
    conversation: list[ConversationMessage]
    conversationEnd: ConversationEnd


class Score(TypedDict):
    id: Id
    metric: str
    value: float
    isPassed: bool
    source: Literal["rule", "judge", "human", "feedback", "code"]
    reason: str | None
    sessionId: str | None
    judgeId: Id | None
    createdAt: Instant


class Trial(TypedDict):
    id: Id
    runId: Id
    caseKey: str
    index: int
    output: TargetOutput | None
    isPassed: bool
    error: str | None
    latencyMs: int | None
    costMicroUsd: int | None
    judgeCostMicroUsd: int | None
    isCostPartial: bool
    traceId: str | None
    scores: list[Score]

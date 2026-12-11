"""Trace types."""

from __future__ import annotations

from typing import Any, Literal

from typing_extensions import TypedDict

from hyperion.types.common import Id, Instant
from hyperion.types.runs import Score


class Trace(TypedDict):
    id: Id
    traceId: str
    sessionId: str | None
    externalUserId: str | None
    name: str
    targetKey: str | None
    targetVersion: int | None
    environment: str | None
    status: Literal["ok", "error"]
    input: str | None
    output: str | None
    model: str | None
    tokensInput: int
    tokensOutput: int
    costMicroUsd: int | None
    isCostPartial: bool
    spanCount: int
    tags: list[str]
    metadata: dict[str, Any]
    runId: Id | None
    startedAt: Instant
    endedAt: Instant | None
    durationMs: int | None


class Span(TypedDict):
    spanId: str
    parentSpanId: str | None
    name: str
    kind: str
    operation: str | None
    model: str | None
    provider: str | None
    status: Literal["unset", "ok", "error"]
    statusMessage: str | None
    input: str | None
    output: str | None
    tokensInput: int
    tokensOutput: int
    costMicroUsd: int | None
    attributes: dict[str, Any]
    events: list[Any]
    startedAt: Instant
    endedAt: Instant | None
    durationMs: int | None


class Feedback(TypedDict):
    id: Id
    traceId: str
    value: Literal[1, -1]
    comment: str | None
    externalUserId: str | None
    caseId: Id | None
    createdAt: Instant


class TraceDetail(Trace):
    spans: list[Span]
    scores: list[Score]
    feedback: list[Feedback]


class ScoreSummary(TypedDict):
    count: int
    passed: int


class SessionRow(TypedDict):
    sessionId: str
    traceCount: int
    firstAt: Instant
    lastAt: Instant
    externalUserId: str | None
    scoreSummary: ScoreSummary | None


class SessionDetail(TypedDict):
    data: list[Trace]
    nextCursor: str | None
    scores: list[Score]


class FeedbackTally(TypedDict):
    positive: int
    negative: int


class UserScores(TypedDict):
    count: int
    passed: int


class EndUser(TypedDict):
    externalUserId: str
    traceCount: int
    sessionCount: int
    errorCount: int
    firstSeenAt: Instant | None
    lastSeenAt: Instant | None
    costMicroUsd: int | None
    isCostPartial: bool
    tokensInput: int
    tokensOutput: int
    feedback: FeedbackTally
    scores: UserScores


class EndUserDetail(EndUser):
    recentSessions: list[SessionRow]

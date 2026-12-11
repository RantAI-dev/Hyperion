"""Operations types (datasets, prompts, judges, etc)."""

from __future__ import annotations

from typing import Any, Literal

from typing_extensions import NotRequired, TypedDict

from hyperion.types.common import Id, Instant
from hyperion.types.runs import Run
from hyperion.types.suites import Assertion
from hyperion.types.targets import Target, TargetVersion


class OverviewTarget(TypedDict):
    target: Target
    latestVersion: TargetVersion | None
    latestRun: Run | None
    previousRun: Run | None
    passRateDelta: float | None
    openAlerts: int


class Overview(TypedDict):
    targets: list[OverviewTarget]
    recentRuns: list[Run]
    tracesLast24h: int
    feedbackNegativeLast24h: int
    costMicroUsdLast24h: int | None
    isCostPartialLast24h: bool


class Slo(TypedDict):
    id: Id
    projectId: Id
    targetId: Id | None
    name: str
    indicator: str
    comparator: Literal["gte", "lte"]
    objective: float
    windowMinutes: int
    isEnabled: bool
    state: Literal["ok", "breached", "no_data"]
    lastValue: float | None
    lastEvaluatedAt: Instant | None
    createdAt: Instant


class Alert(TypedDict):
    id: Id
    sloId: Id
    state: Literal["firing", "resolved"]
    value: float | None
    firedAt: Instant
    resolvedAt: Instant | None
    slo: dict[str, Any]


class OnlineEvaluator(TypedDict):
    id: Id
    projectId: Id
    name: str
    assertion: Assertion
    sampleRate: float
    filter: dict[str, Any]
    judgeId: Id | None
    isEnabled: bool
    createdAt: Instant
    updatedAt: Instant


class Webhook(TypedDict):
    id: Id
    url: str
    eventTypes: list[str]
    isEnabled: bool
    createdAt: Instant


class Judge(TypedDict):
    id: Id
    key: str
    name: str
    provider: Literal["openai", "anthropic"]
    model: str
    config: dict[str, Any]
    isDefault: bool
    agreement: dict[str, Any] | None
    createdAt: Instant


class Dataset(TypedDict):
    id: Id
    key: str
    name: str
    description: str
    version: int
    itemCount: NotRequired[int]
    createdAt: Instant
    updatedAt: Instant


class Prompt(TypedDict):
    id: Id
    key: str
    name: str
    description: str
    latestVersion: NotRequired[int]
    labels: NotRequired[dict[str, int]]
    createdAt: Instant
    updatedAt: Instant


class AnnotationQueue(TypedDict):
    id: Id
    name: str
    description: str
    rubric: list[dict[str, Any]]
    pendingCount: NotRequired[int]
    createdAt: Instant


class DatasetItem(TypedDict):
    id: Id
    input: Any
    expected: str | None
    context: list[str]
    metadata: dict[str, Any]
    sourceTraceId: str | None
    createdAt: Instant


class DatasetDetail(Dataset):
    items: list[DatasetItem]
    nextCursor: str | None


class JudgeCalibrationItem(TypedDict):
    id: Id
    judgeId: Id
    assertion: dict[str, Any]
    input: str
    output: str
    context: list[str]
    expected: str | None
    humanValue: float
    judgeValue: float | None
    judgeReason: str | None
    createdAt: Instant


class PromptVersion(TypedDict):
    id: Id
    version: int
    template: Any
    variables: list[str]
    model: str | None
    params: dict[str, Any]
    note: str
    createdAt: Instant


class PromptDetail(Prompt):
    versions: list[PromptVersion]


class AnnotationItem(TypedDict):
    id: Id
    queueId: Id
    traceId: str | None
    trialId: Id | None
    input: str | None
    output: str | None
    expected: str | None
    reason: str
    createdAt: Instant


class ModelPrice(TypedDict):
    provider: str
    modelPrefix: str
    inputMicroUsdPerMtok: int
    outputMicroUsdPerMtok: int

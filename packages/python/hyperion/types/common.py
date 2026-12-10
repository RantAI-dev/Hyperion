"""Common aliases and literals."""

from __future__ import annotations

from typing import Any, Literal

from typing_extensions import TypedDict

Id = str
Instant = str
RunStatus = Literal["queued", "running", "succeeded", "failed", "cancelled"]
Scope = Literal["ingest", "read", "write", "admin"]
Role = Literal["owner", "admin", "member", "viewer"]
TargetKind = Literal["http", "openai", "anthropic", "callback"]
SuiteLevel = Literal["platform", "org", "agent"]
CaseChange = Literal["regressed", "improved", "unchanged", "added", "removed"]
Severity = Literal["low", "medium", "high", "critical"]
EmbedView = Literal["agent_quality", "run_diff", "trace"]
EmbedPermission = Literal["read", "write_cases", "feedback"]
Phase = Literal["input", "output"]
OnFail = Literal["block", "flag"]


class Page(TypedDict):
    data: list[Any]
    nextCursor: str | None

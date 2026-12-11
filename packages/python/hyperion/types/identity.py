"""Identity and project types."""

from __future__ import annotations

from typing import Any

from typing_extensions import TypedDict

from hyperion.types.common import Id, Instant, Role, Scope


class User(TypedDict):
    id: Id
    email: str
    name: str
    isInstanceAdmin: bool
    createdAt: Instant


class Org(TypedDict):
    id: Id
    slug: str
    name: str
    externalId: str | None
    createdAt: Instant
    updatedAt: Instant


class Me(TypedDict):
    user: User
    orgs: list[dict[str, Any]]


class ProjectSettings(TypedDict):
    retentionDays: int | None
    redaction: dict[str, Any]
    budgetMicroUsdPerMonth: int | None


class Project(TypedDict):
    id: Id
    orgId: Id
    slug: str
    name: str
    externalId: str | None
    settings: dict[str, Any]
    createdAt: Instant
    updatedAt: Instant


class Member(TypedDict):
    userId: Id
    email: str
    name: str
    role: Role
    createdAt: Instant


class ApiKey(TypedDict):
    id: Id
    orgId: Id
    projectId: Id | None
    name: str
    prefix: str
    scopes: list[Scope]
    lastUsedAt: Instant | None
    revokedAt: Instant | None
    createdAt: Instant


class EmbedKey(TypedDict):
    id: Id
    orgId: Id
    name: str
    allowedOrigins: list[str]
    revokedAt: Instant | None
    createdAt: Instant


class SecretName(TypedDict):
    name: str
    createdAt: Instant
    updatedAt: Instant


class AuditEvent(TypedDict):
    id: Id
    orgId: Id
    projectId: Id | None
    actorType: str
    actorId: str | None
    action: str
    resourceType: str
    resourceId: str | None
    data: dict[str, Any]
    createdAt: Instant

"""Sync client mirroring packages/sdk/src/client.ts."""

from __future__ import annotations

import os
import time
import uuid
from collections.abc import Callable, Iterator
from typing import Any
from urllib.parse import quote

from hyperion.http import Http, HyperionError
from hyperion.prompts import Prompts
from hyperion.types import (
    EndUser,
    EndUserDetail,
    Feedback,
    GuardDecision,
    Org,
    Page,
    Project,
    Run,
    Score,
    Suite,
    Target,
    TraceDetail,
    VersionQuality,
)


def _env(name: str) -> str | None:
    v = os.getenv(name)
    return v if v else None


def _seg(value: str) -> str:
    return quote(value, safe="")


def _random_key() -> str:
    return str(uuid.uuid4())


class Targets:
    def __init__(self, client: Hyperion) -> None:
        self._client = client

    def get(self, id_or_key: str) -> Target:
        return self._client._http.request(
            "GET", self._client._project(f"/targets/{_seg(id_or_key)}")
        )

    def list(self) -> Iterator[Target]:
        yield from self._client._paginate("/targets")

    def publish_version(
        self,
        id_or_key: str,
        version: dict[str, Any] | None = None,
        *,
        label: str | None = None,
        model: str | None = None,
        prompt_revisions: dict[str, Any] | None = None,
        tool_set: Any | None = None,
        kb_snapshot_hash: str | None = None,
        change_kinds: list[str] | None = None,
        config_override: Any | None = None,
        metadata: dict[str, Any] | None = None,
        idempotency_key: str | None = None,
        **kwargs: Any,
    ) -> dict[str, Any]:
        body: dict[str, Any] = {}
        if version is not None:
            body.update(version)
        # snake_case kwargs -> camelCase wire
        if label is not None:
            body["label"] = label
        if model is not None:
            body["model"] = model
        if prompt_revisions is not None:
            body["promptRevisions"] = prompt_revisions
        if tool_set is not None:
            body["toolSet"] = tool_set
        if kb_snapshot_hash is not None:
            body["kbSnapshotHash"] = kb_snapshot_hash
        if change_kinds is not None:
            body["changeKinds"] = change_kinds
        if config_override is not None:
            body["configOverride"] = config_override
        if metadata is not None:
            body["metadata"] = metadata
        body.update(kwargs)
        key = idempotency_key or _random_key()
        return self._client._http.request(
            "POST",
            self._client._project(f"/targets/{_seg(id_or_key)}/versions"),
            body=body,
            idempotency_key=key,
        )

    def quality(self, id_or_key: str, limit: int = 20) -> list[VersionQuality]:
        result = self._client._http.request(
            "GET",
            self._client._project(f"/targets/{_seg(id_or_key)}/quality"),
            query={"limit": limit},
        )
        return result["data"] if isinstance(result, dict) else result


class Runs:
    def __init__(self, client: Hyperion) -> None:
        self._client = client

    def get(self, run_id: str) -> Run:
        return self._client._http.request("GET", self._client._project(f"/runs/{_seg(run_id)}"))

    def start(
        self,
        suite_id: str | None = None,
        target_id: str | None = None,
        target_version_id: str | None = None,
        trials: int | None = None,
        budget_micro_usd: int | None = None,
        trigger: str | None = None,
        idempotency_key: str | None = None,
        body: dict[str, Any] | None = None,
    ) -> Run:
        payload: dict[str, Any] = {}
        if body is not None:
            payload.update(body)
        elif suite_id is not None and target_id is not None:
            payload["suiteId"] = suite_id
            payload["targetId"] = target_id
            if target_version_id is not None:
                payload["targetVersionId"] = target_version_id
            if trials is not None:
                payload["trials"] = trials
            if budget_micro_usd is not None:
                payload["budgetMicroUsd"] = budget_micro_usd
            if trigger is not None:
                payload["trigger"] = trigger
            for k, v in list(payload.items()):
                if v is None:
                    del payload[k]
        else:
            # allow positional dict style like TS
            if suite_id is not None and isinstance(suite_id, dict):
                payload = dict(suite_id)  # type: ignore[arg-type]
        key = idempotency_key or _random_key()
        return self._client._http.request(
            "POST", self._client._project("/runs"), body=payload, idempotency_key=key
        )

    def cancel(self, run_id: str) -> Run:
        return self._client._http.request(
            "POST", self._client._project(f"/runs/{_seg(run_id)}/cancel")
        )

    def wait(
        self,
        run_id: str,
        timeout_ms: int = 600_000,
        interval_ms: int = 2_000,
    ) -> Run:
        deadline = time.time() + timeout_ms / 1000
        while True:
            run: Run = self._client._http.request(
                "GET", self._client._project(f"/runs/{_seg(run_id)}")
            )
            if run["status"] not in ("queued", "running"):
                return run
            if time.time() + interval_ms / 1000 > deadline:
                raise HyperionError(
                    409,
                    "run_not_finished",
                    "The run did not finish in time.",
                    None,
                    None,
                    {"runId": run_id},
                )
            time.sleep(interval_ms / 1000)


class Suites:
    def __init__(self, client: Hyperion) -> None:
        self._client = client

    def list(self) -> Iterator[Suite]:
        yield from self._client._paginate("/suites")

    def push_source(
        self,
        key: str,
        source: str,
        level: str | None = None,
        target_key: str | None = None,
        parent_key: str | None = None,
        where: dict[str, Any] | None = None,
    ) -> dict[str, Any]:
        query: dict[str, Any] = {}
        if where:
            query.update(where)
        if level is not None:
            query["level"] = level
        if target_key is not None:
            query["targetKey"] = target_key
        if parent_key is not None:
            query["parentKey"] = parent_key
        return self._client._http.request(
            "PUT",
            self._client._project(f"/suites/by-key/{_seg(key)}/source"),
            text=source,
            content_type="application/yaml",
            query=query,
        )


class Traces:
    def __init__(self, client: Hyperion) -> None:
        self._client = client

    def get(self, trace_id: str) -> TraceDetail:
        return self._client._http.request("GET", self._client._project(f"/traces/{_seg(trace_id)}"))


class Users:
    def __init__(self, client: Hyperion) -> None:
        self._client = client

    def list(
        self,
        from_: str | None = None,
        to: str | None = None,
        q: str | None = None,
        sort: str | None = None,
        limit: int | None = None,
    ) -> Iterator[EndUser]:
        query = {
            "from": from_,
            "to": to,
            "q": q,
            "sort": sort,
            "limit": limit,
        }
        yield from self._client.paginate(
            "/users", {key: value for key, value in query.items() if value is not None}
        )

    def get(
        self, external_user_id: str, from_: str | None = None, to: str | None = None
    ) -> EndUserDetail:
        query = {"from": from_, "to": to}
        return self._client._http.request(
            "GET",
            self._client._project(f"/users/{_seg(external_user_id)}"),
            query={key: value for key, value in query.items() if value is not None},
        )


class Feedbacks:
    def __init__(self, client: Hyperion) -> None:
        self._client = client

    def create(
        self,
        trace_id: str | None = None,
        value: int | None = None,
        comment: str | None = None,
        external_user_id: str | None = None,
        body: dict[str, Any] | None = None,
    ) -> Feedback:
        payload: dict[str, Any] = {}
        if body is not None:
            payload.update(body)
        else:
            if trace_id is not None:
                payload["traceId"] = trace_id
            if value is not None:
                payload["value"] = value
            if comment is not None:
                payload["comment"] = comment
            if external_user_id is not None:
                payload["externalUserId"] = external_user_id
        return self._client._http.request("POST", self._client._project("/feedback"), body=payload)


class Scores:
    def __init__(self, client: Hyperion) -> None:
        self._client = client

    def create(
        self,
        entries: list[dict[str, Any]],
        *,
        idempotency_key: str | None = None,
    ) -> list[Score]:
        """Post scores production code produced for traces (1–100 items, all or nothing)."""
        key = idempotency_key or _random_key()
        result = self._client._http.request(
            "POST",
            self._client._project("/scores"),
            body={"scores": entries},
            idempotency_key=key,
        )
        return result["data"] if isinstance(result, dict) else result


class Provisioning:
    def __init__(self, client: Hyperion) -> None:
        self._client = client

    def upsert_org(
        self,
        external_id: str,
        name: str | None = None,
        slug: str | None = None,
        body: dict[str, Any] | None = None,
    ) -> Org:
        payload: dict[str, Any] = {}
        if body is not None:
            payload.update(body)
        else:
            if name is not None:
                payload["name"] = name
            if slug is not None:
                payload["slug"] = slug
        return self._client._http.request(
            "PUT", f"/v1/provisioning/orgs/{_seg(external_id)}", body=payload
        )

    def upsert_project(
        self,
        org_external_id: str,
        project_external_id: str,
        name: str | None = None,
        body: dict[str, Any] | None = None,
    ) -> Project:
        payload: dict[str, Any] = {}
        if body is not None:
            payload.update(body)
        else:
            if name is not None:
                payload["name"] = name
        return self._client._http.request(
            "PUT",
            f"/v1/provisioning/orgs/{_seg(org_external_id)}/projects/{_seg(project_external_id)}",
            body=payload,
        )


class Hyperion:
    def __init__(
        self,
        base_url: str | None = None,
        api_key: str | None = None,
        project: str | None = None,
        timeout_ms: float | None = None,
        timeout: float | None = None,
        max_retries: int | None = None,
        transport: Any | None = None,
        client: Any | None = None,
        now: Callable[[], float] | None = None,
    ) -> None:
        base = base_url or _env("HYPERION_URL")
        if not base:
            raise TypeError("Hyperion: baseUrl (or HYPERION_URL) is required.")
        key = api_key or _env("HYPERION_API_KEY") or ""
        tout = (
            timeout
            if timeout is not None
            else (timeout_ms / 1000 if timeout_ms is not None else 30.0)
        )
        self._http = Http(
            base_url=base,
            api_key=key,
            timeout=tout,
            max_retries=max_retries if max_retries is not None else 3,
            transport=transport,
            client=client,
        )
        self._project_id = project or _env("HYPERION_PROJECT")
        self._prompts = Prompts(self._http, self._project, lambda: self._project_id or "", now)

    def _project(self, path: str) -> str:
        if not self._project_id:
            raise TypeError("Hyperion: project (or HYPERION_PROJECT) is required for this call.")
        return f"/v1/projects/{_seg(self._project_id)}{path}"

    def paginate(self, path: str, query: dict[str, Any] | None = None) -> Iterator[Any]:
        query = dict(query or {})
        cursor: str | None = None
        while True:
            page: Page = self._http.request(
                "GET", self._project(path), query={**query, "cursor": cursor}
            )
            yield from page["data"]
            cursor = page.get("nextCursor")
            if not cursor:
                break

    def _paginate(self, suffix: str) -> Iterator[Any]:
        # internal helper used by targets/suites; returns iterator
        yield from self.paginate(suffix)

    def gate(self, body: dict[str, Any], wait_seconds: int | None = None) -> dict[str, Any]:
        payload = dict(body)
        if wait_seconds is not None:
            payload["waitSeconds"] = wait_seconds
        return self._http.request("POST", self._project("/gate"), body=payload)

    def guard(self, policy_key: str, text: str, trace_id: str | None = None) -> GuardDecision:
        body: dict[str, Any] = {"text": text}
        if trace_id is not None:
            body["traceId"] = trace_id
        return self._http.request("POST", self._project(f"/guard/{_seg(policy_key)}"), body=body)

    @property
    def targets(self) -> Targets:
        return Targets(self)

    @property
    def runs(self) -> Runs:
        return Runs(self)

    @property
    def suites(self) -> Suites:
        return Suites(self)

    @property
    def traces(self) -> Traces:
        return Traces(self)

    @property
    def users(self) -> Users:
        return Users(self)

    @property
    def feedback(self) -> Feedbacks:
        return Feedbacks(self)

    @property
    def prompts(self) -> Prompts:
        """Fetch a prompt by label or version, with a cache and a fallback."""
        return self._prompts

    @property
    def scores(self) -> Scores:
        return Scores(self)

    @property
    def provisioning(self) -> Provisioning:
        return Provisioning(self)

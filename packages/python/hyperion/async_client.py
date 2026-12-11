"""Async client mirroring the sync client."""

from __future__ import annotations

import os
import time
import uuid
from collections.abc import AsyncIterator, Callable
from typing import Any
from urllib.parse import quote

from hyperion.http import AsyncHttp, HyperionError
from hyperion.prompts import AsyncPrompts
from hyperion.types import EndUser, Page, Run, Suite, Target


def _env(name: str) -> str | None:
    v = os.getenv(name)
    return v if v else None


def _seg(v: str) -> str:
    return quote(v, safe="")


def _random_key() -> str:
    return str(uuid.uuid4())


class AsyncTargets:
    def __init__(self, client: AsyncHyperion) -> None:
        self._client = client

    def get(self, id_or_key: str) -> Any:
        return self._client._http.request(
            "GET", self._client._project(f"/targets/{_seg(id_or_key)}")
        )

    async def list(self) -> AsyncIterator[Target]:
        async for item in self._client._paginate("/targets"):
            yield item

    def publish_version(
        self, id_or_key: str, version: dict[str, Any] | None = None, **kw: Any
    ) -> Any:
        body = dict(version) if version else {}
        # snake_case mapping
        mapping = {
            "label": "label",
            "model": "model",
            "prompt_revisions": "promptRevisions",
            "tool_set": "toolSet",
            "kb_snapshot_hash": "kbSnapshotHash",
            "change_kinds": "changeKinds",
            "config_override": "configOverride",
            "metadata": "metadata",
        }
        for k, v in kw.items():
            if k in mapping:
                body[mapping[k]] = v
            elif k == "idempotency_key":
                continue
            else:
                body[k] = v
        key = kw.get("idempotency_key") or _random_key()
        return self._client._http.request(
            "POST",
            self._client._project(f"/targets/{_seg(id_or_key)}/versions"),
            body=body,
            idempotency_key=key,
        )

    def quality(self, id_or_key: str, limit: int = 20) -> Any:
        async def _inner():
            r = await self._client._http.request(
                "GET",
                self._client._project(f"/targets/{_seg(id_or_key)}/quality"),
                query={"limit": limit},
            )
            return r["data"] if isinstance(r, dict) else r

        return _inner()


class AsyncRuns:
    def __init__(self, client: AsyncHyperion) -> None:
        self._client = client

    def get(self, run_id: str) -> Any:
        return self._client._http.request("GET", self._client._project(f"/runs/{_seg(run_id)}"))

    def start(self, suite_id: str | None = None, target_id: str | None = None, **kw: Any) -> Any:
        payload: dict[str, Any] = {}
        if isinstance(suite_id, dict):
            payload.update(suite_id)  # type: ignore[arg-type]
        elif suite_id is not None and target_id is not None:
            payload["suiteId"] = suite_id
            payload["targetId"] = target_id
            if "target_version_id" in kw and kw["target_version_id"] is not None:
                payload["targetVersionId"] = kw.pop("target_version_id")
            if "trials" in kw and kw["trials"] is not None:
                payload["trials"] = kw.pop("trials")
            if "budget_micro_usd" in kw and kw["budget_micro_usd"] is not None:
                payload["budgetMicroUsd"] = kw.pop("budget_micro_usd")
            if "trigger" in kw and kw["trigger"] is not None:
                payload["trigger"] = kw.pop("trigger")
        payload.update(kw)
        key = kw.get("idempotency_key") or _random_key()
        return self._client._http.request(
            "POST", self._client._project("/runs"), body=payload, idempotency_key=key
        )

    def cancel(self, run_id: str) -> Any:
        return self._client._http.request(
            "POST", self._client._project(f"/runs/{_seg(run_id)}/cancel")
        )

    async def wait(self, run_id: str, timeout_ms: int = 600_000, interval_ms: int = 2_000) -> Run:
        import asyncio

        deadline = time.time() + timeout_ms / 1000
        while True:
            run: Run = await self._client._http.request(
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
            await asyncio.sleep(interval_ms / 1000)


class AsyncSuites:
    def __init__(self, client: AsyncHyperion) -> None:
        self._client = client

    async def list(self) -> AsyncIterator[Suite]:
        async for item in self._client._paginate("/suites"):
            yield item

    def push_source(self, key: str, source: str, **kw: Any) -> Any:
        query: dict[str, Any] = {}
        if kw.get("where"):
            query.update(kw["where"])
        if kw.get("level"):
            query["level"] = kw["level"]
        if kw.get("target_key"):
            query["targetKey"] = kw["target_key"]
        if kw.get("parent_key"):
            query["parentKey"] = kw["parent_key"]
        return self._client._http.request(
            "PUT",
            self._client._project(f"/suites/by-key/{_seg(key)}/source"),
            text=source,
            content_type="application/yaml",
            query=query,
        )


class AsyncTraces:
    def __init__(self, client: AsyncHyperion) -> None:
        self._client = client

    def get(self, trace_id: str) -> Any:
        return self._client._http.request("GET", self._client._project(f"/traces/{_seg(trace_id)}"))


class AsyncUsers:
    def __init__(self, client: AsyncHyperion) -> None:
        self._client = client

    async def list(
        self,
        from_: str | None = None,
        to: str | None = None,
        q: str | None = None,
        sort: str | None = None,
        limit: int | None = None,
    ) -> AsyncIterator[EndUser]:
        query = {
            "from": from_,
            "to": to,
            "q": q,
            "sort": sort,
            "limit": limit,
        }
        async for item in self._client._paginate(
            "/users", {key: value for key, value in query.items() if value is not None}
        ):
            yield item

    def get(self, external_user_id: str, from_: str | None = None, to: str | None = None) -> Any:
        query = {"from": from_, "to": to}
        return self._client._http.request(
            "GET",
            self._client._project(f"/users/{_seg(external_user_id)}"),
            query={key: value for key, value in query.items() if value is not None},
        )


class AsyncFeedbacks:
    def __init__(self, client: AsyncHyperion) -> None:
        self._client = client

    def create(self, trace_id: str | None = None, value: int | None = None, **kw: Any) -> Any:
        payload: dict[str, Any] = {}
        if kw.get("body"):
            payload.update(kw["body"])
        else:
            if trace_id is not None:
                payload["traceId"] = trace_id
            if value is not None:
                payload["value"] = value
            if kw.get("comment") is not None:
                payload["comment"] = kw["comment"]
            if kw.get("external_user_id") is not None:
                payload["externalUserId"] = kw["external_user_id"]
        return self._client._http.request("POST", self._client._project("/feedback"), body=payload)


class AsyncScores:
    def __init__(self, client: AsyncHyperion) -> None:
        self._client = client

    async def create(
        self,
        entries: list[dict[str, Any]],
        *,
        idempotency_key: str | None = None,
    ) -> Any:
        """Post scores production code produced for traces (1–100 items, all or nothing)."""
        key = idempotency_key or _random_key()
        result = await self._client._http.request(
            "POST",
            self._client._project("/scores"),
            body={"scores": entries},
            idempotency_key=key,
        )
        return result["data"] if isinstance(result, dict) else result


class AsyncProvisioning:
    def __init__(self, client: AsyncHyperion) -> None:
        self._client = client

    def upsert_org(self, external_id: str, **kw: Any) -> Any:
        payload: dict[str, Any] = {}
        if kw.get("body"):
            payload.update(kw["body"])
        else:
            if kw.get("name") is not None:
                payload["name"] = kw["name"]
            if kw.get("slug") is not None:
                payload["slug"] = kw["slug"]
        return self._client._http.request(
            "PUT", f"/v1/provisioning/orgs/{_seg(external_id)}", body=payload
        )

    def upsert_project(self, org_external_id: str, project_external_id: str, **kw: Any) -> Any:
        payload: dict[str, Any] = {}
        if kw.get("body"):
            payload.update(kw["body"])
        else:
            if kw.get("name") is not None:
                payload["name"] = kw["name"]
        return self._client._http.request(
            "PUT",
            f"/v1/provisioning/orgs/{_seg(org_external_id)}/projects/{_seg(project_external_id)}",
            body=payload,
        )


class AsyncHyperion:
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
        self._http = AsyncHttp(
            base_url=base,
            api_key=key,
            timeout=tout,
            max_retries=max_retries if max_retries is not None else 3,
            transport=transport,
            client=client,
        )
        self._project_id = project or _env("HYPERION_PROJECT")
        self._prompts = AsyncPrompts(self._http, self._project, lambda: self._project_id or "", now)

    def _project(self, path: str) -> str:
        if not self._project_id:
            raise TypeError("Hyperion: project (or HYPERION_PROJECT) is required for this call.")
        return f"/v1/projects/{_seg(self._project_id)}{path}"

    async def _paginate(
        self, suffix: str, query: dict[str, Any] | None = None
    ) -> AsyncIterator[Any]:
        query = dict(query or {})
        cursor: str | None = None
        while True:
            page: Page = await self._http.request(
                "GET", self._project(suffix), query={**query, "cursor": cursor}
            )
            for item in page["data"]:
                yield item
            cursor = page.get("nextCursor")
            if not cursor:
                break

    def gate(self, body: dict[str, Any], wait_seconds: int | None = None) -> Any:
        payload = dict(body)
        if wait_seconds is not None:
            payload["waitSeconds"] = wait_seconds
        return self._http.request("POST", self._project("/gate"), body=payload)

    def guard(self, policy_key: str, text: str, trace_id: str | None = None) -> Any:
        body: dict[str, Any] = {"text": text}
        if trace_id is not None:
            body["traceId"] = trace_id
        return self._http.request("POST", self._project(f"/guard/{_seg(policy_key)}"), body=body)

    @property
    def targets(self) -> AsyncTargets:
        return AsyncTargets(self)

    @property
    def runs(self) -> AsyncRuns:
        return AsyncRuns(self)

    @property
    def suites(self) -> AsyncSuites:
        return AsyncSuites(self)

    @property
    def traces(self) -> AsyncTraces:
        return AsyncTraces(self)

    @property
    def users(self) -> AsyncUsers:
        return AsyncUsers(self)

    @property
    def feedback(self) -> AsyncFeedbacks:
        return AsyncFeedbacks(self)

    @property
    def prompts(self) -> AsyncPrompts:
        """Fetch a prompt by label or version, with a cache and a fallback."""
        return self._prompts

    @property
    def scores(self) -> AsyncScores:
        return AsyncScores(self)

    @property
    def provisioning(self) -> AsyncProvisioning:
        return AsyncProvisioning(self)

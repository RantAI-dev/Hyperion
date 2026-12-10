"""HS256 JWT embed token, mirroring packages/sdk/src/embed.ts."""

from __future__ import annotations

import base64
import hashlib
import hmac
import json
from datetime import datetime, timezone
from typing import Any, Literal

EmbedView = Literal["agent_quality", "run_diff", "trace"]
EmbedPermission = Literal["read", "write_cases", "feedback"]


def _b64url(data: bytes) -> str:
    return base64.urlsafe_b64encode(data).rstrip(b"=").decode("ascii")


def sign_embed_token(
    *,
    secret: str,
    key_id: str,
    org: str,
    project: str,
    views: list[EmbedView],
    subject: str,
    target: str | None = None,
    permissions: list[EmbedPermission] | None = None,
    ttl_seconds: int | None = None,
    now: datetime | None = None,
) -> str:
    ttl = ttl_seconds if ttl_seconds is not None else 900
    if not isinstance(ttl, int) or ttl < 60 or ttl > 3600:
        raise ValueError("Hyperion: ttlSeconds must be a whole number from 60 to 3600.")
    if not secret:
        raise TypeError("Hyperion: the embed key secret is required.")
    if not views:
        raise TypeError("Hyperion: grant at least one view.")
    iat = int((now or datetime.now(timezone.utc)).timestamp())
    header = {"alg": "HS256", "typ": "JWT", "kid": key_id}
    payload: dict[str, Any] = {
        "iss": key_id,
        "sub": subject,
        "org": org,
        "project": project,
        "target": target if target is not None else None,
        "views": views,
        "permissions": permissions if permissions is not None else ["read"],
        "iat": iat,
        "exp": iat + ttl,
    }
    header_b = _b64url(json.dumps(header, separators=(",", ":")).encode("utf-8"))
    payload_b = _b64url(json.dumps(payload, separators=(",", ":")).encode("utf-8"))
    signing_input = f"{header_b}.{payload_b}".encode("ascii")
    sig = hmac.new(secret.encode("utf-8"), signing_input, hashlib.sha256).digest()
    return f"{header_b}.{payload_b}.{_b64url(sig)}"

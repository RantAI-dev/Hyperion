import base64
import hashlib
import hmac
import json
from datetime import datetime, timezone

from hyperion.embed import sign_embed_token


def _b64url_decode(part: str):
    part += "=" * (-len(part) % 4)
    return json.loads(base64.urlsafe_b64decode(part).decode())


def test_sign_embed_token_claims_and_pinned_token():
    token = sign_embed_token(
        secret="s3cret-value",
        key_id="ek_1",
        org="o1",
        project="p1",
        views=["agent_quality"],
        subject="user-42",
        target="t1",
        ttl_seconds=600,
        now=datetime(2026, 12, 10, 8, 0, tzinfo=timezone.utc),
    )
    header, payload, sig = token.split(".")
    assert _b64url_decode(header) == {"alg": "HS256", "typ": "JWT", "kid": "ek_1"}
    assert _b64url_decode(payload) == {
        "iss": "ek_1",
        "sub": "user-42",
        "org": "o1",
        "project": "p1",
        "target": "t1",
        "views": ["agent_quality"],
        "permissions": ["read"],
        "iat": 1796889600,
        "exp": 1796890200,
    }
    # byte-for-byte pinned token (computed with stdlib hmac/hashlib)
    expected = "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCIsImtpZCI6ImVrXzEifQ.eyJpc3MiOiJla18xIiwic3ViIjoidXNlci00MiIsIm9yZyI6Im8xIiwicHJvamVjdCI6InAxIiwidGFyZ2V0IjoidDEiLCJ2aWV3cyI6WyJhZ2VudF9xdWFsaXR5Il0sInBlcm1pc3Npb25zIjpbInJlYWQiXSwiaWF0IjoxNzk2ODg5NjAwLCJleHAiOjE3OTY4OTAyMDB9._62xdiGKRsda9SingxbHRpc9sBimtz3I_05OtJKlnS0"
    assert token == expected


def test_sign_embed_token_signature_verifies():
    token = sign_embed_token(
        secret="s3cret-value",
        key_id="ek_1",
        org="o1",
        project="p1",
        views=["agent_quality"],
        subject="user-42",
        now=datetime(2026, 12, 10, 8, 0, tzinfo=timezone.utc),
    )
    h, p, s = token.split(".")
    sig = base64.urlsafe_b64decode(s + "=" * (-len(s) % 4))
    expected_sig = hmac.new(b"s3cret-value", f"{h}.{p}".encode(), hashlib.sha256).digest()
    assert hmac.compare_digest(sig, expected_sig)
    # wrong secret fails
    wrong = hmac.new(b"other", f"{h}.{p}".encode(), hashlib.sha256).digest()
    assert not hmac.compare_digest(sig, wrong)


def test_sign_embed_token_rejects_bad_inputs():
    base = dict(
        secret="s",
        key_id="ek",
        org="o",
        project="p",
        views=["trace"],
        subject="u",
        now=datetime(2026, 12, 10, 8, 0, tzinfo=timezone.utc),
    )
    for bad in (30, 3601, 90.5):
        try:
            sign_embed_token(**base, ttl_seconds=bad)  # type: ignore[arg-type]
            raise AssertionError("unreachable")
        except ValueError:
            pass
    try:
        sign_embed_token(**{**base, "secret": ""})
        raise AssertionError("unreachable")
    except TypeError:
        pass
    try:
        sign_embed_token(**{**base, "views": []})
        raise AssertionError("unreachable")
    except TypeError:
        pass

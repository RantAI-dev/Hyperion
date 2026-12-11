#!/usr/bin/env python3
"""A tiny HTTP code scorer for Hyperion, Python standard library only.

Scores a trial by one rule: the answer mentions a refund. Run it, then point a suite's
`http` assertion at it:

    python3 http_scorer.py            # serves POST http://127.0.0.1:8123/score
    # or: python3 http_scorer.py 9000 # another port

Hyperion POSTs `{caseKey, input, output, expected, context, metadata, vars}`; the answer is
`{score, isPassed?, reason?}`. The `output` is the trial's recorded output; `output.text` is
the assistant's answer here.
"""

import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


def score(payload: dict) -> dict:
    output = payload.get("output") or {}
    text = (output.get("text") or "").lower()
    if "refund" in text:
        return {"score": 0.9, "reason": "Mentions the refund."}
    return {"score": 0.2, "reason": "Never mentions the refund."}


class Handler(BaseHTTPRequestHandler):
    def do_POST(self) -> None:  # noqa: N802 - http.server API name
        length = int(self.headers.get("Content-Length") or 0)
        try:
            payload = json.loads(self.rfile.read(length))
        except ValueError:
            payload = {}
        answer = score(payload)
        body = json.dumps(answer).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt: str, *args: object) -> None:
        print(fmt % args, file=sys.stderr)


if __name__ == "__main__":
    if len(sys.argv) > 1:
        port = int(sys.argv[1])
    else:
        port = int(os.environ.get("SCORER_PORT") or 8123)
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    print(f"http scorer on http://127.0.0.1:{port}/score")
    server.serve_forever()

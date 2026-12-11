#!/usr/bin/env python3
"""A tiny fake agent for examples/scorers/example.suite.yaml, Python standard library only.

The example suite's target is an HTTP agent at http://127.0.0.1:8137/answer. Run this to give
it something to call:

    python3 answer_stub.py   # POST http://127.0.0.1:8137/answer

Answers anything refund-shaped with a refund answer and everything else with a greeting.
"""

import json
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer


class Handler(BaseHTTPRequestHandler):
    def do_POST(self) -> None:  # noqa: N802 - http.server API name
        length = int(self.headers.get("Content-Length") or 0)
        try:
            payload = json.loads(self.rfile.read(length))
        except ValueError:
            payload = {}
        text = (payload.get("input") or "").lower()
        if "refund" in text:
            answer = "You can refund within 14 days of receiving your order."
        else:
            answer = "Halo! How can I help you today?"
        body = json.dumps({"text": answer}).encode()
        self.send_response(200)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        self.end_headers()
        self.wfile.write(body)

    def log_message(self, fmt: str, *args: object) -> None:
        print(fmt % args, file=sys.stderr)


if __name__ == "__main__":
    port = int(sys.argv[1]) if len(sys.argv) > 1 else 8137
    server = ThreadingHTTPServer(("127.0.0.1", port), Handler)
    print(f"fake agent on http://127.0.0.1:{port}/answer")
    server.serve_forever()

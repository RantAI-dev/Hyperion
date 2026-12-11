#!/usr/bin/env python3
"""Write every OTLP/HTTP trace export body a program sends to disk, exactly as sent.

``python3 capture.py <output-dir>`` listens on ``127.0.0.1:4318``. Each ``POST /v1/traces`` (and
``/otlp/v1/traces``) body is stored as ``0001.json`` or ``0001.pb`` according to the request's
content type, then the exporter gets an empty successful OTLP response. The fixtures in
``rust/crates/hyperion-ingest/tests/fixtures`` are these files, renamed for the framework.

This is a recording tool, not part of ``scripts/check.sh``: no Python dependency may enter the gate.
"""

from __future__ import annotations

import gzip
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

HOST = "127.0.0.1"
PORT = 4318


def main() -> None:
    if len(sys.argv) != 2:
        print("usage: capture.py <output-dir>", file=sys.stderr)
        raise SystemExit(2)
    output = sys.argv[1]
    os.makedirs(output, exist_ok=True)
    counter = {"n": 0}

    class Handler(BaseHTTPRequestHandler):
        protocol_version = "HTTP/1.1"

        def log_message(self, *_args: object) -> None:
            pass

        def _body(self) -> bytes:
            if "chunked" in (self.headers.get("transfer-encoding") or "").lower():
                pieces = []
                while True:
                    line = self.rfile.readline().strip()
                    size = int(line.split(b";")[0] or b"0", 16)
                    if size == 0:
                        self.rfile.readline()
                        break
                    pieces.append(self.rfile.read(size))
                    self.rfile.read(2)
                return b"".join(pieces)
            length = int(self.headers.get("content-length") or "0")
            return self.rfile.read(length) if length else b""

        def do_POST(self) -> None:  # noqa: N802 - the base class names it
            body = self._body()
            if "gzip" in (self.headers.get("content-encoding") or "").lower():
                body = gzip.decompress(body)
            media = (self.headers.get("content-type") or "").split(";")[0].strip()
            suffix = "json" if media == "application/json" else "pb"
            counter["n"] += 1
            path = os.path.join(output, f"{counter['n']:04d}.{suffix}")
            with open(path, "wb") as handle:
                handle.write(body)
            print(f"captured {len(body)} bytes -> {path}", flush=True)
            response = b"{}" if suffix == "json" else b""
            self.send_response(200)
            self.send_header("content-type", media or "application/x-protobuf")
            self.send_header("content-length", str(len(response)))
            self.end_headers()
            self.wfile.write(response)

    server = ThreadingHTTPServer((HOST, PORT), Handler)
    print(f"capture listening on http://{HOST}:{PORT}", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()

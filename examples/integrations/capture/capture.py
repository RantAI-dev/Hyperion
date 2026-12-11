#!/usr/bin/env python3
"""Write every OTLP/HTTP trace export body a program sends to disk, ready to commit.

``python3 capture.py <output-dir>`` listens on ``127.0.0.1:4318``. Each ``POST /v1/traces`` (and
``/otlp/v1/traces``) body is stored as ``0001.json`` or ``0001.pb`` according to the request's
content type, then the exporter gets an empty successful OTLP response.

Resource attributes are reduced to an allowlist before writing. A real export carries the host
name, host id, OS version, process id and executable path; a fixture committed to this repository
must not. The body is otherwise unchanged.

This is a recording tool, not part of ``scripts/check.sh``: no Python dependency may enter the gate.
Install its one pinned dependency first:

    python3 -m venv .venv && . .venv/bin/activate
    pip install -r requirements.txt
"""

from __future__ import annotations

import gzip
import json
import os
import sys
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

from opentelemetry.proto.collector.trace.v1.trace_service_pb2 import (
    ExportTraceServiceRequest,
)

HOST = "127.0.0.1"
PORT = 4318

# What a test may rely on. Everything else describes the recording machine, not the trace. The
# `hyperion.*` keys are the ids a program sets for itself and are the point of the demo.
ALLOWED_RESOURCE_KEYS = {
    "service.name",
    "service.version",
    "telemetry.sdk.name",
    "telemetry.sdk.language",
    "telemetry.sdk.version",
}


def allowed_resource_key(key: str | None) -> bool:
    return key in ALLOWED_RESOURCE_KEYS or (key or "").startswith("hyperion.")


def scrub_json(body: bytes) -> bytes:
    document = json.loads(body)
    for resource_spans in document.get("resourceSpans", []):
        resource = resource_spans.get("resource") or {}
        attributes = resource.get("attributes")
        if isinstance(attributes, list):
            resource["attributes"] = [
                item for item in attributes if allowed_resource_key(item.get("key"))
            ]
    return json.dumps(document, separators=(",", ":")).encode()


def scrub_protobuf(body: bytes) -> bytes:
    request = ExportTraceServiceRequest()
    request.ParseFromString(body)
    for resource_spans in request.resource_spans:
        if resource_spans.HasField("resource"):
            kept = [
                item
                for item in resource_spans.resource.attributes
                if allowed_resource_key(item.key)
            ]
            del resource_spans.resource.attributes[:]
            resource_spans.resource.attributes.extend(kept)
    return request.SerializeToString()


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
            if "gzip" in (self.headers.get("content-encoding") or "").lower() or body[:2] == b"\x1f\x8b":
                body = gzip.decompress(body)
            media = (self.headers.get("content-type") or "").split(";")[0].strip()
            is_json = media == "application/json"
            body = scrub_json(body) if is_json else scrub_protobuf(body)
            counter["n"] += 1
            path = os.path.join(output, f"{counter['n']:04d}.{'json' if is_json else 'pb'}")
            with open(path, "wb") as handle:
                handle.write(body)
            print(f"captured {len(body)} bytes -> {path}", flush=True)
            response = b"{}" if is_json else b""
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

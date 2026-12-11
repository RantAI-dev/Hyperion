# OTLP capture server

Writes every OTLP/HTTP trace export body a program sends to disk, ready to commit, and answers with
an empty successful OTLP response.

```bash
python3 -m venv .venv && . .venv/bin/activate
pip install -r requirements.txt
python3 capture.py /tmp/capture
# captured 2630 bytes -> /tmp/capture/0001.pb
```

The file is `0001.json` for `application/json` and `0001.pb` for protobuf, numbered in arrival
order. Every framework fixture under `rust/crates/hyperion-ingest/tests/fixtures/` is one of these
files, renamed. This is a recording tool, not part of `scripts/check.sh`.

Resource attributes are reduced to an allowlist before writing: `service.name`, `service.version`,
the three `telemetry.sdk.*` names, and anything under `hyperion.*` that the program set for itself.
A real export also carries the host name, host id, OS version, process id and executable path; a
fixture committed here must not. `no_fixture_carries_the_recording_machine` fails the gate if one
gets through.

Handles both `Content-Length` and chunked bodies (the Node exporter streams chunked) and gzip. Its
one dependency is `opentelemetry-proto`, pinned in `requirements.txt`, used to read and rewrite the
protobuf form.

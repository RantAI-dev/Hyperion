# OTLP capture server

Writes every OTLP/HTTP trace export body a program sends to disk, exactly as sent (after
decompressing a `Content-Encoding: gzip` body), and answers with an empty successful OTLP response.

```bash
python3 capture.py /tmp/capture
# captured 2810 bytes -> /tmp/capture/0001.pb
```

The file is `0001.json` for `application/json` and `0001.pb` for protobuf, numbered in arrival
order. Every fixture under `rust/crates/hyperion-ingest/tests/fixtures/` whose name is a framework
is one of these files, renamed. This is a recording tool, not part of `scripts/check.sh`: the gate
never needs Python.

Handles both `Content-Length` and chunked bodies, because the Node OpenTelemetry exporter streams
chunked and the Python exporters buffer.

# Mock OpenAI server

A deterministic, offline OpenAI-compatible server used by every example. It answers
`POST /v1/chat/completions` and `POST /v1/responses`, streaming and not, from one script:

1. the first model call returns a `get_order_status` tool call with `{"orderId": "A-1001"}`;
2. once the request contains that tool's result, the model answers
   `Order A-1001 has shipped and will arrive tomorrow.`

Token counts are always 42 input and 7 output, so a recorded trace has stable numbers. The clock
is fixed and nothing leaves the machine.

```bash
python3 server.py            # http://127.0.0.1:4010/v1
```

No dependency and no key. The examples point their provider at
`http://127.0.0.1:4010/v1`.

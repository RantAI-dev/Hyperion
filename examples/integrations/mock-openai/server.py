#!/usr/bin/env python3
"""A deterministic, offline OpenAI-compatible server for the integration examples.

It answers Chat Completions and the Responses API, streaming and not, from one fixed script:

* the first model call asks for the tool ``get_order_status`` with ``{"orderId": "A-1001"}``;
* once the request carries that tool's result, the model answers in text.

Nothing here talks to the network and no key is read. Token counts are fixed so a recorded trace
has stable numbers. Run it with ``python3 server.py`` and point a framework's base URL at
``http://127.0.0.1:4010/v1``.
"""

from __future__ import annotations

import json
import time
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
from typing import Any

HOST = "127.0.0.1"
PORT = 4010
MODEL = "gpt-4o-mini"

TOOL_NAME = "get_order_status"
TOOL_ARGUMENTS = json.dumps({"orderId": "A-1001"}, separators=(",", ":"))
FINAL_ANSWER = "Order A-1001 has shipped and will arrive tomorrow."

PROMPT_TOKENS = 42
COMPLETION_TOKENS = 7


def _now() -> int:
    # Fixed clock: a recording is compared field by field, so nothing may drift between runs.
    return 1_700_000_000


def _has_tool_result(body: dict[str, Any]) -> bool:
    for message in body.get("messages") or []:
        if message.get("role") == "tool":
            return True
    for item in body.get("input") or []:
        if isinstance(item, dict) and item.get("type") == "function_call_output":
            return True
    return False


def _chat_completion(body: dict[str, Any]) -> dict[str, Any]:
    finished = _has_tool_result(body)
    message: dict[str, Any]
    if finished:
        message = {"role": "assistant", "content": FINAL_ANSWER}
        finish_reason = "stop"
    else:
        message = {
            "role": "assistant",
            "content": None,
            "tool_calls": [
                {
                    "id": "call_demo_1",
                    "type": "function",
                    "function": {"name": TOOL_NAME, "arguments": TOOL_ARGUMENTS},
                }
            ],
        }
        finish_reason = "tool_calls"
    return {
        "id": "chatcmpl-demo",
        "object": "chat.completion",
        "created": _now(),
        "model": MODEL,
        "choices": [{"index": 0, "message": message, "finish_reason": finish_reason}],
        "usage": {
            "prompt_tokens": PROMPT_TOKENS,
            "completion_tokens": COMPLETION_TOKENS,
            "total_tokens": PROMPT_TOKENS + COMPLETION_TOKENS,
        },
    }


def _response_object(body: dict[str, Any]) -> dict[str, Any]:
    finished = _has_tool_result(body)
    if finished:
        output = [
            {
                "id": "msg_demo_1",
                "type": "message",
                "status": "completed",
                "role": "assistant",
                "content": [
                    {"type": "output_text", "text": FINAL_ANSWER, "annotations": []}
                ],
            }
        ]
    else:
        output = [
            {
                "id": "fc_demo_1",
                "type": "function_call",
                "status": "completed",
                "call_id": "call_demo_1",
                "name": TOOL_NAME,
                "arguments": TOOL_ARGUMENTS,
            }
        ]
    return {
        "id": "resp_demo_1",
        "object": "response",
        "created_at": _now(),
        "status": "completed",
        "model": MODEL,
        "output": output,
        "parallel_tool_calls": False,
        "tool_choice": "auto",
        "tools": body.get("tools") or [],
        "usage": {
            "input_tokens": PROMPT_TOKENS,
            "input_tokens_details": {"cached_tokens": 0},
            "output_tokens": COMPLETION_TOKENS,
            "output_tokens_details": {"reasoning_tokens": 0},
            "total_tokens": PROMPT_TOKENS + COMPLETION_TOKENS,
        },
    }


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, *_args: Any) -> None:
        pass

    def _read_json(self) -> dict[str, Any]:
        length = int(self.headers.get("content-length") or "0")
        raw = self.rfile.read(length) if length else b"{}"
        return json.loads(raw or b"{}")

    def _send_json(self, status: int, payload: dict[str, Any]) -> None:
        data = json.dumps(payload).encode()
        self.send_response(status)
        self.send_header("content-type", "application/json")
        self.send_header("content-length", str(len(data)))
        self.end_headers()
        self.wfile.write(data)

    def _send_sse(self, events: list[dict[str, Any]], done: str = "[DONE]") -> None:
        self.send_response(200)
        self.send_header("content-type", "text/event-stream")
        self.send_header("cache-control", "no-cache")
        self.send_header("connection", "close")
        self.end_headers()
        for event in events:
            name = event.pop("event", None)
            if name:
                self.wfile.write(f"event: {name}\n".encode())
            self.wfile.write(f"data: {json.dumps(event)}\n\n".encode())
            self.wfile.flush()
        self.wfile.write(f"data: {done}\n\n".encode())
        self.wfile.flush()

    def do_GET(self) -> None:  # noqa: N802 - the base class names it
        if self.path.rstrip("/") in ("/health", "/v1/models"):
            if self.path.rstrip("/") == "/health":
                self._send_json(200, {"status": "ok"})
            else:
                self._send_json(200, {"object": "list", "data": [{"id": MODEL, "object": "model"}]})
            return
        self._send_json(404, {"error": {"message": "not found"}})

    def do_POST(self) -> None:  # noqa: N802 - the base class names it
        path = self.path.split("?")[0].rstrip("/")
        body = self._read_json()
        if path == "/v1/chat/completions":
            if body.get("stream"):
                self._chat_stream(body)
            else:
                self._send_json(200, _chat_completion(body))
            return
        if path == "/v1/responses":
            if body.get("stream"):
                self._responses_stream(body)
            else:
                self._send_json(200, _response_object(body))
            return
        self._send_json(404, {"error": {"message": "not found"}})

    def _chat_stream(self, body: dict[str, Any]) -> None:
        finished = _has_tool_result(body)
        base = {
            "id": "chatcmpl-demo",
            "object": "chat.completion.chunk",
            "created": _now(),
            "model": MODEL,
        }
        events: list[dict[str, Any]] = []
        if finished:
            events.append(
                {
                    **base,
                    "choices": [
                        {
                            "index": 0,
                            "delta": {"role": "assistant", "content": FINAL_ANSWER},
                            "finish_reason": None,
                        }
                    ],
                }
            )
            events.append(
                {
                    **base,
                    "choices": [{"index": 0, "delta": {}, "finish_reason": "stop"}],
                }
            )
        else:
            events.append(
                {
                    **base,
                    "choices": [
                        {
                            "index": 0,
                            "delta": {"role": "assistant", "content": ""},
                            "finish_reason": None,
                        }
                    ],
                }
            )
            events.append(
                {
                    **base,
                    "choices": [
                        {
                            "index": 0,
                            "delta": {
                                "tool_calls": [
                                    {
                                        "index": 0,
                                        "id": "call_demo_1",
                                        "type": "function",
                                        "function": {"name": TOOL_NAME, "arguments": ""},
                                    }
                                ]
                            },
                            "finish_reason": None,
                        }
                    ],
                }
            )
            events.append(
                {
                    **base,
                    "choices": [
                        {
                            "index": 0,
                            "delta": {
                                "tool_calls": [
                                    {
                                        "index": 0,
                                        "function": {"arguments": TOOL_ARGUMENTS},
                                    }
                                ]
                            },
                            "finish_reason": None,
                        }
                    ],
                }
            )
            events.append(
                {
                    **base,
                    "choices": [{"index": 0, "delta": {}, "finish_reason": "tool_calls"}],
                }
            )
        # The usage chunk is what makes the AI SDK and the OpenAI instrumentation report tokens on
        # a streamed call; without include_usage they would record none.
        events.append(
            {
                **base,
                "choices": [],
                "usage": {
                    "prompt_tokens": PROMPT_TOKENS,
                    "completion_tokens": COMPLETION_TOKENS,
                    "total_tokens": PROMPT_TOKENS + COMPLETION_TOKENS,
                },
            }
        )
        self._send_sse(events)

    def _responses_stream(self, body: dict[str, Any]) -> None:
        finished = _has_tool_result(body)
        response = _response_object(body)
        created = {"type": "response.created", "response": {**response, "status": "in_progress"}}
        events: list[dict[str, Any]] = [created]
        if finished:
            events.extend(
                [
                    {
                        "type": "response.output_item.added",
                        "output_index": 0,
                        "item": {**response["output"][0], "content": [], "status": "in_progress"},
                    },
                    {
                        "type": "response.output_text.delta",
                        "item_id": "msg_demo_1",
                        "output_index": 0,
                        "content_index": 0,
                        "delta": FINAL_ANSWER,
                    },
                    {
                        "type": "response.output_item.done",
                        "output_index": 0,
                        "item": response["output"][0],
                    },
                ]
            )
        else:
            events.extend(
                [
                    {
                        "type": "response.output_item.added",
                        "output_index": 0,
                        "item": {
                            **response["output"][0],
                            "arguments": "",
                            "status": "in_progress",
                        },
                    },
                    {
                        "type": "response.function_call_arguments.delta",
                        "item_id": "fc_demo_1",
                        "output_index": 0,
                        "delta": TOOL_ARGUMENTS,
                    },
                    {
                        "type": "response.function_call_arguments.done",
                        "item_id": "fc_demo_1",
                        "output_index": 0,
                        "arguments": TOOL_ARGUMENTS,
                    },
                    {
                        "type": "response.output_item.done",
                        "output_index": 0,
                        "item": response["output"][0],
                    },
                ]
            )
        events.append({"type": "response.completed", "response": response})
        self._send_sse(events)


def main() -> None:
    server = ThreadingHTTPServer((HOST, PORT), Handler)
    print(f"mock-openai listening on http://{HOST}:{PORT}/v1", flush=True)
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    finally:
        server.server_close()


if __name__ == "__main__":
    main()

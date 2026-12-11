#!/usr/bin/env python3
"""A tiny script code scorer for Hyperion, Python standard library only.

Reads the trial JSON on stdin, prints `{score, isPassed?, reason?}` on stdout. Run it from a
suite with a `script` assertion (only `hyperion eval run` runs script scorers):

    assert:
      - type: script
        command: [python3, script_scorer.py]

Scores by one rule: the answer mentions a refund. The working directory is the suite file's
directory, so a relative path like `script_scorer.py` works.
"""

import json
import sys


def main() -> None:
    payload = json.load(sys.stdin)
    output = payload.get("output") or {}
    text = (output.get("text") or "").lower()
    if "refund" in text:
        answer = {"score": 0.9, "reason": "Mentions the refund."}
    else:
        answer = {"score": 0.2, "reason": "Never mentions the refund."}
    print(json.dumps(answer))


if __name__ == "__main__":
    main()

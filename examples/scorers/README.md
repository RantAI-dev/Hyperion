# Code scorers

Two tiny scorers in the shapes a suite can use, plus a fake agent and a suite to run them on.
Python standard library only.

| File                   | What it does                                                                 |
|------------------------|------------------------------------------------------------------------------|
| `http_scorer.py`       | HTTP scorer: `POST /score` answers `{score, reason?}` by whether the output mentions a refund. |
| `script_scorer.py`     | Script scorer: reads the trial on stdin, prints the same answer on stdout.  |
| `answer_stub.py`       | Fake agent answering the example suite's target (`POST /answer`).            |
| `example.suite.yaml`   | One case scored by both scorers.                                             |

Both scorers receive `{caseKey, input, output, expected, context, metadata, vars}` and answer
`{score: 0..1, isPassed?, reason?}`.

## Run it

```bash
python3 answer_stub.py &   # the target, :8137

python3 http_scorer.py &   # the HTTP scorer, :8123

hyperion eval run example.suite.yaml
```

The report shows one `refund_mentioned` score from the HTTP scorer and one
`refund_mentioned_local` from the script scorer.

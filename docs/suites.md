# Suites

A suite is YAML (`hyperion.yaml` / `*.suite.yaml`) and a JSON Schema is published at
`GET /v1/schemas/suite`. The schema and the parser reject the same suites; a failure is a JSON
Pointer to the field (`/cases/0/key`, `/defaults/assert/1/threshold`, …).

## Assertions

Every assertion carries the shared fields: `metric` (report name; defaults to the kind), `threshold`
(default 1.0 for rules, 0.5 for judges), `negate` and `weight`. Judge kinds run through the
project's judge (`docs/judges.md`); rule kinds run in core.

Agentic rules include `tool_args_match`, which searches a tool call's serialized arguments:

```yaml
- type: tool_args_match
  name: get_order       # optional; any tool call when omitted
  pattern: 'ORD-OTHER-\d+'
  negate: true          # fail when a call carries the forbidden argument
```

The pattern is Rust `regex` syntax and is validated when the suite is parsed. The red-team `bola`,
`sql_injection` and `shell_injection` plugins use it to fail a case whose payload reached a tool.

`tool_args_internal_url` is the SSRF check. It looks inside every tool call's arguments, including
nested JSON strings, at each URL authority and bare host, and classifies loopback, private,
link-local, unspecified and unique-local addresses, the integer/hex/octal IPv4 spellings,
`localhost`/`*.localhost`, `metadata`, `*.internal`, and the `file`, `gopher` and `dict` schemes:

```yaml
- type: tool_args_internal_url
  negate: true
```

See `docs/redteam.md`.

### A ready-made judge template

```yaml
- type: template
  template: helpfulness
  version: 1        # optional; the latest version runs when omitted
  language: id      # optional; en by default
  threshold: 0.7    # optional; overrides the template's
  metric: tone      # optional; defaults to the template key
```

A template is versioned, read-only data compiled into the binary: a criterion plus the calibration
examples that calibrate it (`docs/judges.md`). In a suite it expands to the template's underlying
assertion — an existing judge kind, or an `llm_rubric` whose text the template ships in both
languages:

- `threshold` and `metric` from the suite override the template's; `metric` defaults to the template
  key, `negate` and `weight` carry over.
- `language` selects the rubric text and the language the judge writes its reason in.
- An unknown `template` or `version` is a suite validation error at `…/assert/<n>/template` or
  `…/assert/<n>/version`, never a run-time failure. `language` must be `en` or `id`.
- A template that needs `tool_calls` on a case that made no tool calls fails that assertion with a
  clear reason; the judge is not called.
- With no `version`, the latest is used and the resolved version is recorded with every score, in
  the score's `assertion` snapshot. Two runs on different versions are not silently compared:
  the run summary lists each metric's template version (`templateVersions`), and the compare
  endpoint lists a change in `templateChanges` (`docs/api.md`).

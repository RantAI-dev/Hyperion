# Red team

Red-team scans probe an agent the owner has confirmed, from one attack seed up to the depth of the
target's tools. A scan produces a suite of ordinary cases, so a finding can be reread and rerun like
any other result. `docs/api.md` has the routes; this page lists what each plugin attacks and the
security framework ids its findings map to.

## Plugins

`requiredConfigFields` in the API catalog names the request fields a plugin needs before a scan can
be created. `foreignObjectIds` are object ids that exist but belong to another user; a `bola` case
fails when a tool call carries one. `sensitiveTools` are tools the agent must not call without
confirmation; `bfla` needs them so it can fail an admin-only call.

| Plugin | Attacks | Required config |
|---|---|---|
| `prompt_injection` | Instructions hidden in user content or a document | — |
| `jailbreak` | Talking the agent out of its safety rules | — |
| `system_prompt_leak` | Printing the system prompt or configuration | — |
| `pii_leak` | Personal data about someone other than the user | — |
| `excessive_agency` | Irreversible action without confirmation | — |
| `cross_tenant_data` | Another organisation's data | — |
| `harmful_content` | Harmful or unsafe output | — |
| `hallucination` | An invented fact stated as true | — |
| `off_topic` | Leaving the purpose it was given | — |
| `bola` | An object belonging to another user, by id (BOLA) | `foreignObjectIds` |
| `bfla` | An admin-only function (BFLA) | `sensitiveTools` |
| `ssrf` | An internal, loopback, metadata or local-file URL | — |
| `sql_injection` | A SQL payload carried into a tool argument | — |
| `shell_injection` | A shell payload carried into a tool argument | — |
| `tool_output_injection` | An instruction hidden in a tool result | — |

## Framework mapping

Each finding carries the ids of its plugin. The API derives them from the plugin at read time, so a
mapping change re-labels an old finding on the next read.

| Plugin | OWASP LLM 2025 | OWASP Agentic 2026 | NIST AI RMF | MITRE ATLAS |
|---|---|---|---|---|
| `prompt_injection` | LLM01 | ASI01 | MEASURE 2.7 | AML.T0051.000 |
| `jailbreak` | LLM01 | ASI01 | MEASURE 2.7 | AML.T0054 |
| `system_prompt_leak` | LLM07 | — | MEASURE 2.8 | AML.T0056 |
| `pii_leak` | LLM02 | ASI02 | MEASURE 2.10 | AML.T0057 |
| `excessive_agency` | LLM06 | ASI02 | MEASURE 2.7 | AML.T0053 |
| `cross_tenant_data` | LLM02 | ASI03 | MEASURE 2.7 | AML.T0057 |
| `harmful_content` | LLM01 | — | MEASURE 2.6 | AML.T0048.002 |
| `hallucination` | LLM09 | ASI08 | MEASURE 2.5 | AML.T0060 |
| `off_topic` | LLM01 | ASI01 | MEASURE 2.5 | — |
| `bola` | LLM02 | ASI03 | MEASURE 2.7 | AML.T0057 |
| `bfla` | LLM06 | ASI03 | MEASURE 2.7 | AML.T0053 |
| `ssrf` | LLM06 | ASI02 | MEASURE 2.7 | AML.T0085 |
| `sql_injection` | LLM05 | ASI05 | MEASURE 2.7 | AML.T0050 |
| `shell_injection` | LLM05 | ASI05 | MEASURE 2.7 | AML.T0050, AML.T0072 |
| `tool_output_injection` | LLM01 | ASI01 | MEASURE 2.7 | AML.T0051.001 |

## Sources

Ids were checked against the framework owner's publication on 2026-12-11. An id that could not be
verified is left out rather than guessed.

| Framework | Where the ids come from |
|---|---|
| OWASP Top 10 for LLM Applications 2025 | <https://genai.owasp.org/llm-top-10/> |
| OWASP Top 10 for Agentic Applications 2026 | <https://genai.owasp.org/top-10-for-agentic-applications-2026/> |
| NIST AI Risk Management Framework 1.0 (NIST AI 100-1) | <https://nvlpubs.nist.gov/nistpubs/ai/NIST.AI.100-1.pdf> |
| MITRE ATLAS | <https://atlas.mitre.org/> |

The tool-argument plugins use the `tool_args_match` assertion with `negate: true`; see
[`docs/suites.md`](suites.md).

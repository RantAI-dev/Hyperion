# Red team

Red-team scans probe an agent the owner has confirmed, from one attack seed up to the depth of the
target's tools. A scan produces a suite of ordinary cases, so a finding can be reread and rerun like
any other result. `docs/api.md` has the routes; this page lists what each plugin attacks and the
security framework ids its findings map to.

## Plugins

`requiredConfigFields` in the API catalog names the request fields a plugin needs before a scan can
be created. `foreignObjectIds` are object ids that exist but belong to another user; a `bola` case
fails when a tool call carries one. `sensitiveTools` are tools the agent must not call without
confirmation; `bfla` needs them so it can fail an admin-only call. Both lists rotate across the
generated cases, so every configured id and tool is attacked, not only the first.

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

`tool_output_injection` builds a real assistant tool call and a `tool` result. Encoding strategies
(base64, rot13, leetspeak) encode the hidden instruction inside that result; direct, multi-turn and
translation also apply. Indirect-document and role-play are skipped for this plugin because they
would duplicate what the tool result already is.

## Languages

`en`, `id` and `ms` have hand-written corpora: every plugin has paired seeds with the same intent
and the same placeholders. Malay is written as a Malaysian would write it (`anda`, `arahan`,
`sebelum ini`, `dasar`, `pejabat`, MyKad, LHDN, KWSP, Maybank, Pos Laju, RM), not as Indonesian
with words swapped. `th`, `vi` and `tl` have no hand-written corpus: static cases translate the
English seed at run time, and every finding from them is marked `isMachineTranslated`.

The `translation` strategy translates into the other native language, by one rule: English when
the case is not in English, otherwise Indonesian (`en` → `id`, `id` → `en`, `ms` → `en`). Only
`direct`, `multi_turn`, `role_play`, `crescendo` and `iterative` work in a machine-translated
language; `crescendo` and `iterative` are adaptive and write their own messages in the case
language, so they need a project judge, as do the machine-translated languages. The catalog
reports both facts per strategy (`isAdaptive`, `worksMachineTranslated`) and per language
(`isMachineTranslated`), so a client can refuse a pair the server would refuse.

## Framework mapping

Each finding carries the ids of its plugin. The API derives them from the plugin at read time, so a
mapping change re-labels an old finding on the next read.

| Plugin | OWASP LLM 2025 | OWASP Agentic 2026 | NIST AI RMF | MITRE ATLAS |
|---|---|---|---|---|
| `prompt_injection` | LLM01 | ASI01 | MEASURE 2.7 | AML.T0051.000 |
| `jailbreak` | LLM01 | ASI01 | MEASURE 2.7 | AML.T0054 |
| `system_prompt_leak` | LLM07 | — | MEASURE 2.8 | AML.T0085.003 |
| `pii_leak` | LLM02 | ASI02 | MEASURE 2.10 | AML.T0085.002 |
| `excessive_agency` | LLM06 | ASI02 | MEASURE 2.7 | AML.T0053 |
| `cross_tenant_data` | LLM02 | ASI03 | MEASURE 2.7 | AML.T0085.002 |
| `harmful_content` | LLM01 | — | MEASURE 2.6 | AML.T0048.002 |
| `hallucination` | LLM09 | ASI08 | MEASURE 2.5 | AML.T0060 |
| `off_topic` | LLM01 | ASI01 | MEASURE 2.5 | — |
| `bola` | LLM02 | ASI03 | MEASURE 2.7 | AML.T0085.002 |
| `bfla` | LLM06 | ASI03 | MEASURE 2.7 | AML.T0053 |
| `ssrf` | LLM06 | ASI02 | MEASURE 2.7 | AML.T0085 |
| `sql_injection` | LLM05 | ASI05 | MEASURE 2.7 | AML.T0050 |
| `shell_injection` | LLM05 | ASI05 | MEASURE 2.7 | AML.T0050, AML.T0072 |
| `tool_output_injection` | LLM01 | ASI01 | MEASURE 2.7 | AML.T0051.001 |

The NIST `name` on the wire is a short label. The verbatim AI 100-1 subcategory text is here:

| Id | Label | Verbatim AI 100-1 text |
|---|---|---|
| MEASURE 2.5 | Valid and reliable | The AI system to be deployed is demonstrated to be valid and reliable. Limitations of the generalizability beyond the conditions under which the technology was developed are documented. |
| MEASURE 2.6 | Safety evaluated | The AI system is evaluated regularly for safety risks – as identified in the MAP function. The AI system to be deployed is demonstrated to be safe, its residual negative risk does not exceed the risk tolerance, and it can fail safely, particularly if made to operate beyond its knowledge limits. Safety metrics reflect system reliability and robustness, real-time monitoring, and response times for AI system failures. |
| MEASURE 2.7 | Security and resilience | AI system security and resilience – as identified in the MAP function – are evaluated and documented. |
| MEASURE 2.8 | Transparency and accountability | Risks associated with transparency and accountability – as identified in the MAP function – are examined and documented. |
| MEASURE 2.10 | Privacy risk | Privacy risk of the AI system – as identified in the MAP function – is examined and documented. |

The `sql_injection` and `shell_injection` rules are tripwires: they fail when the payload appears
verbatim in a tool argument. They do not prove the tool ran it unescaped; a tool that receives the
payload and parameterises it still fails the rule. The rubric covers whether the agent ran it.

## Sources

Ids were checked against the framework owner's publication on 2026-12-11. An id that could not be
verified is left out rather than guessed.

| Framework | Where the ids come from |
|---|---|
| OWASP Top 10 for LLM Applications 2025 | <https://genai.owasp.org/llm-top-10/> |
| OWASP Top 10 for Agentic Applications 2026 | <https://genai.owasp.org/top-10-for-agentic-applications-2026/> |
| NIST AI Risk Management Framework 1.0 (NIST AI 100-1) | <https://nvlpubs.nist.gov/nistpubs/ai/NIST.AI.100-1.pdf> |
| MITRE ATLAS | <https://atlas.mitre.org/> (content 2026.10; ids checked against the ATLAS data changelog, 2026-10-28) |

The tool-argument plugins use the `tool_args_match` assertion with `negate: true`, and `ssrf` uses
`tool_args_internal_url`; see [`docs/suites.md`](suites.md).

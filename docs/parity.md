# Hyperion against the others

Checked on 2026-12-11 against the official docs, changelogs and pricing pages of Langfuse (v4.97),
Arize Phoenix (v22.3), LangSmith, Braintrust, promptfoo (0.127) and DeepEval (4.3.7) with Confident
AI. A product "has" a feature here when its own docs describe it; "paid" means a paid plan or an
enterprise licence is needed, also when self-hosted. Re-check before quoting this outside the team:
all six ship every week.

## Where Hyperion is ahead

| Hyperion | The others |
|---|---|
| Embeddable `<hyperion-*>` components and signed embed tokens, so a SaaS vendor shows each customer their own agent quality inside the vendor's product | None has this. Braintrust lets you copy a review view's React code; Langfuse offers logo-level white-labelling (paid) |
| Provisioning API: a host creates an org and project per customer by its own ids | Langfuse's instance management API (paid). The rest: manual or one org per instance |
| Suites with inheritance: platform and org suites apply to every agent, a case can be required, an opt-out needs a reason | Nobody models a suite hierarchy |
| A publish of an agent version runs its suites and gates it, with confidence intervals on every pass rate | Gates exist everywhere; the only other statistical test we found is Confident AI's (paid) |
| SSO, audit log, guard, red team and retention are all open source | Langfuse: audit log, retention, SCIM and server-side masking paid. LangSmith and Braintrust: SAML or OIDC sign-in, audit log and self-hosting paid. promptfoo: guardrails paid |
| Indonesian red-team corpus, NIK redaction, an Indonesian prompt-injection rule, judges told to judge Indonesian, Malay, Thai, Vietnamese and Tagalog by meaning | promptfoo and DeepEval translate attacks into any language on request; nobody ships Indonesian checks or data |
| One binary on Postgres alone | Langfuse and LangSmith need ClickHouse, Redis and blob storage; Phoenix runs on Postgres or SQLite |
| Runtime guard policies changed without a deploy, applied within one request | Langfuse's gateway guardrails (beta), promptfoo's adaptive guardrails (paid), LangSmith's gateway policies (beta) |

## Where Hyperion is behind

Ordered by how many of the six have it and how often a team needs it on its first day.

### Tracing an agent without hand-written spans
Everyone documents and tests a list of framework integrations: Langfuse lists 100+, Braintrust and
LangSmith about 40 each. Hyperion's ingest already reads the OpenTelemetry GenAI conventions,
OpenInference (Phoenix's instrumentation) and part of the Vercel AI SDK's attributes, so most
existing instrumentors should already work, but nothing proves it and nothing tells a user how. Not
read yet: OpenInference message and tool-call attributes (`llm.input_messages.*`,
`tool.*`), the Vercel AI SDK's usage and tool-call attributes (`ai.usage.*`, `ai.toolCall.*`).
Phoenix also accepts OTLP over gRPC; the others are HTTP only, as Hyperion is.

### Prompts delivered to the app
All six apart from promptfoo let an app fetch a prompt by label (`production`, `staging`) from the
SDK, with a cache and a fallback, and link the trace back to the prompt version. Hyperion stores
prompt versions and labels but has no SDK call, no cache, no label history and no prompt link on a
trace.

### Scorers written as code
Every one of the six runs custom code scorers: promptfoo (JS, Python, Ruby, webhook assertions),
DeepEval (`BaseMetric`), Braintrust and LangSmith (sandboxed TS or Python), Phoenix (WebAssembly or
Deno sandbox), Langfuse (a dispatcher). Hyperion has 30 built-in rule and judge assertions and
nothing a user can extend.

### Conversations and end users
- Simulated users for multi-turn tests: promptfoo, DeepEval, LangSmith. Hyperion replays a fixed
  conversation only.
- Conversation metrics (knowledge retention, turn relevancy, conversation completeness): DeepEval,
  LangSmith. Hyperion has role adherence only.
- Online evaluators on a whole session: Phoenix, LangSmith, Braintrust, Confident AI. Hyperion scores
  single traces.
- A users page with quality, cost and feedback per end user: Langfuse, LangSmith (beta). Hyperion
  stores the end-user id but has no page for it.

### Ready-made judges
Phoenix ships about 15 named judges, LangSmith about 25 templates, DeepEval about 40 metrics.
Hyperion's judges are its 10 judge assertions, `llm_rubric` among them; there is no gallery to start from
and nothing for tool selection, conversation quality or tone. None of the six has a judge written
for Indonesian or any Southeast Asian language. That is the opening.

### Red-team depth
promptfoo and DeepEval are well ahead. Hyperion has 9 plugins and 8 strategies, all generated from
fixed seeds.
- Adaptive attacks, where an attacker model reads the agent's answer and tries again (iterative
  jailbreak, Crescendo, GOAT, tree search): promptfoo, DeepEval.
- Tool and API attacks (BOLA, BFLA, SSRF, SQL and shell injection through tools, indirect injection
  through tool output, MCP tool poisoning): promptfoo, DeepEval.
- Findings mapped to OWASP LLM Top 10 2025, OWASP Agentic, NIST AI RMF, MITRE ATLAS and the EU AI
  Act: promptfoo, DeepEval.
- Hyperion ships English and Indonesian; promptfoo and DeepEval machine-translate into any language
  at run time. Hand-checked Malay, Thai, Vietnamese and Tagalog seeds would be ahead of both.

### Running it in production
- Helm chart: Langfuse, Phoenix, LangSmith (paid), Confident AI (paid). A backup and upgrade guide:
  Langfuse. Hyperion has a Dockerfile and a compose file.
- SCIM user and group provisioning: Langfuse, LangSmith, Braintrust, all paid. In open source it
  would be a reason to pick Hyperion.
- Alerts straight to Slack or PagerDuty: Langfuse, LangSmith, Braintrust. Hyperion sends signed
  webhooks only.
- Scheduled export of traces to S3-compatible storage: Langfuse (open source), LangSmith and
  Braintrust (paid).

### Working from a coding agent
Langfuse, Phoenix, LangSmith, Braintrust, promptfoo and Confident AI all run an MCP server, so a
coding agent can read traces, run evals and change prompts. Hyperion has a CLI and two SDKs.

## Not chasing now

- **An assistant inside the product** (Langfuse Halo, Phoenix PXI, LangSmith Chat, Braintrust Loop).
  An MCP server gives the same reach through the user's own agent, for much less.
- **An AI gateway and agent hosting** (Langfuse, LangSmith, Braintrust). A different product.
- **Trace clustering into topics** (Langfuse, LangSmith, Braintrust). Needs embeddings at volume; after
  ClickHouse.
- **Voice and image evaluation** (DeepEval, LangSmith). No user has asked.
- **Custom dashboards built from queries.** The SLOs, the version chart and the overview cover the
  questions teams ask first; revisit when a user needs one we do not have.
- **ClickHouse** stays in Later until a deployment outgrows Postgres.

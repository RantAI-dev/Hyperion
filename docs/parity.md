# Hyperion against the others

Checked on 2026-12-11 against the official docs, changelogs and pricing pages of Langfuse (v4.97),
Arize Phoenix (v22.3), LangSmith, Braintrust, promptfoo (0.127) and DeepEval (4.3.7) with Confident
AI. A product "has" a feature here when its own docs describe it; "paid" means a paid plan or an
enterprise licence is needed, also when self-hosted. Re-check before quoting this outside the team:
all six ship every week.

Hyperion's own column was updated on 2026-12-11 after M8 and M9 (`docs/roadmap.md`); the other
columns were not re-checked then.

## Where Hyperion is ahead

| Hyperion | The others |
|---|---|
| Embeddable `<hyperion-*>` components and signed embed tokens, so a SaaS vendor shows each customer their own agent quality inside the vendor's product | None has this. Braintrust lets you copy a review view's React code; Langfuse offers logo-level white-labelling (paid) |
| Provisioning API: a host creates an org and project per customer by its own ids | Langfuse's instance management API (paid). The rest: manual or one org per instance |
| Suites with inheritance: platform and org suites apply to every agent, a case can be required, an opt-out needs a reason | Nobody models a suite hierarchy |
| A publish of an agent version runs its suites and gates it, with confidence intervals on every pass rate | Gates exist everywhere; the only other statistical test we found is Confident AI's (paid) |
| SSO, audit log, guard, red team and retention are all open source | Langfuse: audit log, retention, SCIM and server-side masking paid. LangSmith and Braintrust: SAML or OIDC sign-in, audit log and self-hosting paid. promptfoo: guardrails paid |
| Hand-written Indonesian and Malay red-team corpora, NIK and MyKad redaction, prompt-injection rules in both, judge templates in English and Indonesian, judges told to judge Indonesian, Malay, Thai, Vietnamese and Tagalog by meaning. Thai, Vietnamese and Tagalog attacks are translated at run time and every finding says so | promptfoo and DeepEval translate attacks into any language on request; nobody ships Indonesian or Malay checks or data |
| SCIM 2.0 users and groups, groups mapped to roles, in open source | Langfuse, LangSmith, Braintrust: paid |
| Adaptive red teaming (Crescendo with backtracking, iterative), tool attacks and findings mapped to OWASP LLM 2025, OWASP Agentic, NIST AI RMF and MITRE ATLAS, all open source and runnable in Indonesian and Malay | promptfoo and DeepEval have these and more (below) |
| One binary on Postgres alone | Langfuse and LangSmith need ClickHouse, Redis and blob storage; Phoenix runs on Postgres or SQLite |
| Runtime guard policies changed without a deploy, applied within one request | Langfuse's gateway guardrails (beta), promptfoo's adaptive guardrails (paid), LangSmith's gateway policies (beta) |

## Where Hyperion is behind

Ordered by how many of the six have it and how often a team needs it on its first day.

### Tracing an agent without hand-written spans
Langfuse lists 100+ framework integrations, Braintrust and LangSmith about 40 each. Hyperion reads
the OpenTelemetry GenAI conventions, OpenInference and the Vercel AI SDK, and proves six with
recorded exports and a setup page each (`docs/integrations/`): OpenAI Agents SDK, LangChain and
LangGraph, LlamaIndex, Vercel AI SDK, Pydantic AI and CrewAI. Phoenix also accepts OTLP over gRPC;
the others are HTTP only, as Hyperion is.

### Ready-made judges
Phoenix ships about 15 named judges, LangSmith about 25 templates, DeepEval about 40 metrics.
Hyperion has 16 templates with calibration sets, in English and Indonesian, among them tool
selection, task completion, over-refusal and reply language. None yet for tone.

### Red-team depth
Hyperion has 15 plugins and 10 strategies, Crescendo and iterative among them. Still missing:
- GOAT and tree-search attacks: promptfoo, DeepEval.
- MCP tool poisoning: promptfoo, DeepEval.
- An EU AI Act mapping: promptfoo, DeepEval.
- Hand-checked Thai, Vietnamese and Tagalog seeds: nobody on the team can check them, so they are
  translated at run time, as promptfoo and DeepEval do for every language.

### Running it in production
- Helm chart: Langfuse, Phoenix, LangSmith (paid), Confident AI (paid). Hyperion's chart
  (`deploy/helm/hyperion`) has a backup, restore and upgrade guide that a kind smoke test runs end
  to end, as Langfuse documents one. Still missing: a published chart repository.
- Scheduled export of traces to S3-compatible storage: Langfuse (open source), LangSmith and
  Braintrust (paid). Hyperion exports hourly or daily gzip JSON Lines to S3, R2, Google Cloud
  Storage or MinIO. Still missing: STS session credentials and backfilling history.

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

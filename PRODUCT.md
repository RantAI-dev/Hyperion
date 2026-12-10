# Product

<!-- impeccable:product-schema 1 -->

> Inferred from the owner's ideation brief (2026-12-10) while the owner was unavailable; the owner
> said to proceed without approvals. Facts marked *(assumed)* are not confirmed.

## Platform

web

## Stack

delegated: Rust server serving a React 19 + Vite + TanStack Router/Query single-page app, plain CSS
with design tokens shared with the `<hyperion-*>` embed components (Lit). Chosen for one static binary
self-hosting and a typed client.

## Users

1. **Agent builders** (developers): keep suites as code, run them in CI, compare runs, debug traces.
2. **Platform teams** hosting agents for many customers (RantAI Agents is the first): one deployment,
   many tenants, per-agent quality, embedded in their own admin UI.
3. **Customer admins** inside such a platform: want to know "is my agent good, what broke, what got
   blocked" and never need to learn what a span is.
4. **Reviewers and domain experts**: label outputs, correct judges, build golden sets.
5. **Security and compliance**: red-team reports, guardrail evidence, audit trail.

## Product Purpose

One self-hostable platform to trace, evaluate, red-team and monitor AI agents, from a single test
case up to every agent version in a multi-tenant product, and embeddable inside that product.
Success: a team answers "did version 7 of this agent get worse, and why?" in one screen.

## Positioning

The open-source quality layer for platforms that host agents for others: tenant isolation enforced in
the database, per-agent-version history with automatic regression on publish, embeddable
tenant-scoped views, and Indonesian/SEA languages first-class in metrics and red-team corpora.

## Operating Context

The production loop is the product: trace → flag → case → suite → gate → trace. Builders work from a
repository and CI; platform staff and customer admins work in the web app or inside a host product's
admin UI via embedded components. Used during working hours at a desk, often beside an IDE or the
host product's console.

## Capabilities and Constraints

- Suites are the same object whether edited as YAML or in the UI.
- Rule checks run before LLM judges; multiple trials per case; pass rates shown with confidence intervals.
- Judges are themselves tested (calibration sets, agreement with human labels).
- Cost is shown before a run starts; hard budgets per run and project.
- Self-host first: `docker compose up` is the full product. Telemetry: none.
- Terminology: org, project, target (agent), target version, suite, case, assertion, run, trial,
  score, trace, span, session, judge, gate, finding.

## Brand Commitments

- Name: Hyperion (renamed from the working name "Kaji"). *(No logo or visual identity exists yet.)*
- Voice: plain, precise English; Indonesian UI is a goal *(assumed: v1 UI ships in English, copy kept
  translatable)*.

## Evidence on Hand

No customers, benchmarks, testimonials or screenshots exist. RantAI Agents is the first design partner
and dogfood target; do not claim adoption, performance numbers or comparisons beyond feature facts.

## Product Principles

1. Shorten the production loop on every screen: from a bad output to a regression test in one step.
2. Show uncertainty honestly: pass rates with intervals, trials, and what was not measured.
3. Customer admins never need tracing vocabulary; depth is one click away for builders.
4. Isolation and safety are visible: whose data, which version, which judge, what it cost.
5. Deterministic first, statistical where needed, never a single-run verdict presented as truth.

## Accessibility & Inclusion

WCAG 2.2 AA *(assumed)*. Keyboard-complete for reviewers who label at volume. Colour is never the only
carrier of pass/fail state.

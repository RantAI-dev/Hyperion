# Hyperion

Hyperion is an open-source, self-hostable platform to trace, evaluate, red-team and monitor AI
agents, from one test case up to every agent version in a multi-tenant product, and embeddable
inside that product. A Rust server and worker (one `hyperion` binary) on Postgres with row-level
security; a React web app; `<hyperion-*>` embed components; a CLI that runs suites locally and gates CI.

## Commands

| What | Command |
|---|---|
| Everything, before any handoff | `scripts/check.sh` (budget: 10 minutes) |
| Only the parts your change can affect, while iterating | `scripts/check.sh --changed` (budget: 2 minutes) |
| One crate while iterating | `cd rust && cargo clippy -p hyperion-core --all-targets && cargo test -p hyperion-core` |
| One test | `cd rust && cargo test -p hyperion-core suite::tests::parses_the_example_suite` |
| Postgres for tests and local runs | `scripts/dev-db.sh` (prints the URL; tests create and drop their own databases) |
| Run it locally | `cd rust && cargo run -p hyperion-cli -- serve --with-worker` |
| Regenerate error codes after adding a row | `scripts/error-codes.sh --write && python3 packages/python/scripts/generate_error_codes.py` |

## Where code lives

Dependencies point down this list; nothing points up.

- `rust/crates/hyperion-core/` — pure domain: suite format, assertions, scores, stats, comparison,
  gate, red-team generators. No I/O. Imports no other workspace crate.
- `rust/crates/hyperion-providers/` — network adapters: targets and judges. Imports core only.
- `rust/crates/hyperion-db/` — Postgres repositories, RLS session, job queue. Imports core only.
- `rust/crates/hyperion-ingest/` — OTLP decode and normalisation into span and trace rows. Pure; imports no other workspace crate.
- `rust/crates/hyperion-mcp/` — the MCP server for coding agents: the tool table and a backend trait, every tool a call to the REST API. Imports no other workspace crate.
- `rust/crates/hyperion-eval/` — the runner. Imports core and providers.
- `rust/crates/hyperion-api/`, `rust/crates/hyperion-worker/` — server and job loop. Never import each other.
- `rust/crates/hyperion-cli/` — the `hyperion` binary; the composition root.
- `migrations/` — forward-only SQL. A merged migration is never edited.
- `web/` — the web app. `packages/embed/` — embed components. `packages/sdk/` — TS client.
- `docs/architecture.md` — the decisions. `docs/roadmap.md` — milestones and slice status.

## Rules the gate enforces

`scripts/check.sh` and CI fail on these. A rule that exists only as a sentence here will be broken.

1. No `unwrap`, `expect`, `panic!`, `todo!`, `unimplemented!` or slice indexing outside tests; a
   suppression needs `reason = "…"` (workspace clippy lints, `cargo clippy -- -D warnings`).
2. A Rust file over 1,000 lines fails (`scripts/file-size.sh`); split it into submodules.
3. Error codes come only from `.agents/error-codes.tsv`; the generated `error_codes.rs` must be current
   (`scripts/error-codes.sh`).
4. Dependencies: only those in `[workspace.dependencies]` of `rust/Cargo.toml` (protected). Need
   another? Say why in the handoff.
5. Every tenant table has RLS; tenant-scoped database work goes through `hyperion-db`'s tenant
   transaction, which sets `hyperion.org_id`. Raw pool queries on tenant tables return nothing.

## Conventions

The same in every RantAI repository. The full list is `docs/conventions.md`; read it before you add
an endpoint, an error, a log line, a config variable or a table. The ones broken most often:

- Every error response is `{ "error": { "code", "message", "requestId" } }`, built by one function.
- A `code` is a row of `.agents/error-codes.tsv`. New code: add a row, then run both generators in
  the Commands table (Rust and TypeScript, then Python). Never rename or remove a row. Its status
  comes from the table.
- No internal text in a message: no exception text, SQL or upstream response. Log it instead.
- JSON fields are `camelCase`; times are `2026-11-11T08:30:00.000Z` in fields ending `At`.
- A list returns `{ "data": [...], "nextCursor": ... }`, never a bare array.
- Tests assert on the status and the `code`, not on message text.
- Commit subject: `type(scope): summary`.

## Working agreements

1. **Evidence, not claims.** "Green" means you ran `scripts/check.sh` after your last edit and can
   quote its last line. Anything you did not run is `not verified`.
2. **Never weaken a gate to get green.** No deleted or skipped tests, no suppression without a reason
   on the same line, no edits to anything in `.agents/protected-paths`. If a test is wrong, say so
   and stop.
3. **When the plan and the code disagree, do not pick a side silently.** Stop and report, or follow
   the code or contract test and list it under DEVIATIONS in your handoff.
4. **Stay in scope.** Change only the paths your task names. Everything else you noticed goes in the
   handoff.
5. **Proof depends on the change.** Logic or data: a test that failed before and passes now, in
   the module's existing test file. Visual: before and after captures. Server only: the test plus a
   short runtime transcript. Nobody will read your diff; the proof is what gets read.
6. **Comments say why, or nothing.** One line for a constraint the code cannot show. If a line looks
   wrong but is right, say why at that line, or the next reader will "fix" it.
7. **Search before you write.** Look for an existing helper first. A second copy is a review finding.
   New code goes in a file named for what it does, not at the bottom of the nearest big one. The
   gate fails a source file over 600 lines (1,000 for Rust), and a file already over that may only
   shrink.
8. **No new dependency** without the owner's approval. Say why you need it in the handoff.
9. **Keep the gate fast.** If it prints `check: SLOW`, or your change makes it slower, say so in the
   handoff. Speed comes from caching and from smaller crates or packages, never from removing tests.

## Traps

Things that went wrong in this repo. Add a line when the same mistake happens twice. Delete the line
once a lint rule or a test catches it.

- none recorded yet

## Roles

- You are the long-lived thread connected to the tracker: you are the **desk**. Load the `desk` skill.
- Another agent gave you a brief: you are the **worker**. Follow the brief and end with its handoff.
- The desk, or a person, asked you to plan, delegate or review one feature: you are the **lead**.
  Load the `orchestrate` skill first.
- You were asked to bring this repository up to the guidelines, or to clean it up: load the
  `adopt-guidelines` skill.
- You were asked to move code to another language: load the `port-code` skill.

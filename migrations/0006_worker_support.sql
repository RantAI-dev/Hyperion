-- Migration 0006, forward-only: what the worker needs that the first schema could not express.
--
-- 1. A delivery attempt records how long it took, so a slow webhook is visible without the body.
-- 2. The worker gives up on a failing job after five attempts. The old default of three was never
--    tuned; existing queued rows are raised to the same limit so behaviour does not depend on when
--    a job was enqueued.
-- 3. An online evaluator writes one score per metric per trace. The unique index lets the worker
--    insert with `on conflict do nothing`, so a retried job cannot double a metric.

alter table webhook_deliveries add column latency_ms integer;

alter table jobs alter column max_attempts set default 5;
update jobs set max_attempts = 5 where status = 'queued' and max_attempts = 3;

create unique index uq_scores_online_evaluator_trace_metric
  on scores (online_evaluator_id, trace_id, metric)
  where online_evaluator_id is not null;

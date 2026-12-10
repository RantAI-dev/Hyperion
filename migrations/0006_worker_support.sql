-- Migration 0006, forward-only: what the worker needs that the first schema could not express.
--
-- 1. A delivery attempt records how long it took, so a slow webhook is visible without the body.
-- 2. The worker gives up on a failing job after five attempts. The old default of three was never
--    tuned; existing queued rows are raised to the same limit so behaviour does not depend on when
--    a job was enqueued.
-- 3. An online evaluator writes one score per metric per trace. The unique index lets the worker
--    insert with `on conflict do nothing`, so a retried job cannot double a metric. Rows written
--    before the index existed are deduplicated first, keeping the earliest, or the index fails.
-- 4. A judge-scored row records what the judge call cost, so online evaluation cost is visible.
-- 5. A stale job that runs out of attempts records a registry code, not prose, like every other
--    failure. It returns the rows it gave up on so the worker can close their run or scan.

alter table webhook_deliveries add column latency_ms integer;

alter table jobs alter column max_attempts set default 5;
update jobs set max_attempts = 5 where status = 'queued' and max_attempts = 3;

delete from scores extra
using scores keep
where extra.online_evaluator_id is not null
  and keep.online_evaluator_id is not null
  and extra.trace_id is not null
  and keep.trace_id is not null
  and extra.online_evaluator_id = keep.online_evaluator_id
  and extra.trace_id = keep.trace_id
  and extra.metric = keep.metric
  and (keep.created_at, keep.id) < (extra.created_at, extra.id);

create unique index uq_scores_online_evaluator_trace_metric
  on scores (online_evaluator_id, trace_id, metric)
  where online_evaluator_id is not null;

alter table scores add column cost_micro_usd bigint not null default 0;

drop function hyperion_requeue_stale_jobs(integer);

create or replace function hyperion_requeue_stale_jobs(p_stale_seconds integer)
returns table (id uuid, org_id uuid, project_id uuid, kind text, payload jsonb, attempts integer)
language plpgsql security definer set search_path = public as $$
begin
  return query
  with changed as (
    update jobs j
    set status = case when j.attempts >= j.max_attempts then 'failed' else 'queued' end,
        locked_at = null, locked_by = null,
        last_error = case when j.attempts >= j.max_attempts then 'job_stale'
                          else coalesce(j.last_error, 'job_stale') end
    where j.status = 'running'
      and j.locked_at < now() - make_interval(secs => p_stale_seconds)
    returning j.id, j.org_id, j.project_id, j.kind, j.payload, j.attempts, j.status
  )
  select changed.id, changed.org_id, changed.project_id, changed.kind, changed.payload,
         changed.attempts
  from changed
  where changed.status = 'failed';
end
$$;

revoke all on function hyperion_requeue_stale_jobs(integer) from public;
grant execute on function hyperion_requeue_stale_jobs(integer) to hyperion_app;

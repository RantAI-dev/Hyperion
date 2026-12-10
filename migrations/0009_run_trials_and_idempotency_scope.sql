-- 1. An idempotency key belongs to the project and the caller that reserved it. Two projects of
--    one org, or two people, could collide on `POST /runs` with the same key; the response one of
--    them gets back would describe the other's run. The unique index narrows to the scope.
alter table idempotency_keys add column project_id uuid;
alter table idempotency_keys add column caller_id text;
alter table idempotency_keys
  add constraint idempotency_keys_project foreign key (org_id, project_id)
  references projects (org_id, id) on delete cascade;
drop index uq_idempotency_keys_org_id_key;
create unique index uq_idempotency_keys_scope_key on idempotency_keys (
  org_id,
  coalesce(project_id, '00000000-0000-0000-0000-000000000000'::uuid),
  coalesce(caller_id, ''),
  key
);

-- 2. `POST /runs` accepted `trials` and dropped it: the worker always ran the suite's default.
--    NULL keeps the suite default; a number pins the trials per case for this run.
alter table runs add column trials_per_case integer;
alter table runs add constraint runs_trials_per_case_range
  check (trials_per_case is null or trials_per_case between 1 and 100);

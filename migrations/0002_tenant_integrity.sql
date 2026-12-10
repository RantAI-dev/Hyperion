-- Hyperion schema, version 2. Forward-only: never edit this file once merged; add a new migration.
--
-- 1. A child row may only name a parent in its own tenant. Row-level security hides the parent, but
--    a foreign key check runs outside RLS, so every tenant-owned parent gets `(org_id, id)` as a
--    key and every child points at it with both columns. Parents that may be platform rows
--    (`org_id IS NULL`: suites and cases) cannot use a composite key; a trigger checks them with
--    the caller's policies in force.
-- 2. An idempotency key is reserved before the handler runs, so a concurrent repeat sees a
--    reservation instead of racing an upsert.
-- 3. Job completion and heartbeats are fenced by the worker that holds the lease.

-- ---- Tenant-scoped parent keys ---------------------------------------------------------------

alter table projects add constraint uq_projects_org_id_id unique (org_id, id);
alter table targets add constraint uq_targets_org_id_id unique (org_id, id);
alter table target_versions add constraint uq_target_versions_org_id_id unique (org_id, id);
alter table runs add constraint uq_runs_org_id_id unique (org_id, id);
alter table trials add constraint uq_trials_org_id_id unique (org_id, id);
alter table judges add constraint uq_judges_org_id_id unique (org_id, id);
alter table datasets add constraint uq_datasets_org_id_id unique (org_id, id);
alter table prompts add constraint uq_prompts_org_id_id unique (org_id, id);
alter table prompt_versions add constraint uq_prompt_versions_org_id_id unique (org_id, id);
alter table annotation_queues add constraint uq_annotation_queues_org_id_id unique (org_id, id);
alter table annotation_items add constraint uq_annotation_items_org_id_id unique (org_id, id);
alter table slos add constraint uq_slos_org_id_id unique (org_id, id);
alter table webhooks add constraint uq_webhooks_org_id_id unique (org_id, id);
alter table redteam_scans add constraint uq_redteam_scans_org_id_id unique (org_id, id);

-- ---- Composite foreign keys: parent is always tenant-owned ------------------------------------

alter table api_keys drop constraint api_keys_project_id_fkey;
alter table api_keys add constraint fk_api_keys_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table secrets drop constraint secrets_project_id_fkey;
alter table secrets add constraint fk_secrets_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table targets drop constraint targets_project_id_fkey;
alter table targets add constraint fk_targets_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table target_versions drop constraint target_versions_project_id_fkey;
alter table target_versions add constraint fk_target_versions_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table target_versions drop constraint target_versions_target_id_fkey;
alter table target_versions add constraint fk_target_versions_org_target
  foreign key (org_id, target_id) references targets (org_id, id) on delete cascade;

alter table suites drop constraint suites_project_id_fkey;
alter table suites add constraint fk_suites_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table suites drop constraint suites_target_id_fkey;
alter table suites add constraint fk_suites_org_target
  foreign key (org_id, target_id) references targets (org_id, id) on delete cascade;

alter table runs drop constraint runs_project_id_fkey;
alter table runs add constraint fk_runs_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table runs drop constraint runs_target_id_fkey;
alter table runs add constraint fk_runs_org_target
  foreign key (org_id, target_id) references targets (org_id, id) on delete cascade;
alter table runs drop constraint runs_target_version_id_fkey;
alter table runs add constraint fk_runs_org_target_version
  foreign key (org_id, target_version_id) references target_versions (org_id, id)
  on delete set null (target_version_id);
alter table runs drop constraint runs_baseline_run_id_fkey;
alter table runs add constraint fk_runs_org_baseline_run
  foreign key (org_id, baseline_run_id) references runs (org_id, id)
  on delete set null (baseline_run_id);

alter table trials drop constraint trials_project_id_fkey;
alter table trials add constraint fk_trials_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table trials drop constraint trials_run_id_fkey;
alter table trials add constraint fk_trials_org_run
  foreign key (org_id, run_id) references runs (org_id, id) on delete cascade;

alter table traces drop constraint traces_project_id_fkey;
alter table traces add constraint fk_traces_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table traces drop constraint traces_run_id_fkey;
alter table traces add constraint fk_traces_org_run
  foreign key (org_id, run_id) references runs (org_id, id) on delete set null (run_id);

alter table spans drop constraint spans_project_id_fkey;
alter table spans add constraint fk_spans_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table judges drop constraint judges_project_id_fkey;
alter table judges add constraint fk_judges_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table judge_calibration_items drop constraint judge_calibration_items_judge_id_fkey;
alter table judge_calibration_items add constraint fk_judge_calibration_items_org_judge
  foreign key (org_id, judge_id) references judges (org_id, id) on delete cascade;

alter table scores drop constraint scores_project_id_fkey;
alter table scores add constraint fk_scores_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table scores drop constraint scores_run_id_fkey;
alter table scores add constraint fk_scores_org_run
  foreign key (org_id, run_id) references runs (org_id, id) on delete cascade;
alter table scores drop constraint scores_trial_id_fkey;
alter table scores add constraint fk_scores_org_trial
  foreign key (org_id, trial_id) references trials (org_id, id) on delete cascade;
alter table scores drop constraint scores_judge_id_fkey;
alter table scores add constraint fk_scores_org_judge
  foreign key (org_id, judge_id) references judges (org_id, id)
  on delete set null (judge_id);

alter table feedback drop constraint feedback_project_id_fkey;
alter table feedback add constraint fk_feedback_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table datasets drop constraint datasets_project_id_fkey;
alter table datasets add constraint fk_datasets_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table dataset_items drop constraint dataset_items_dataset_id_fkey;
alter table dataset_items add constraint fk_dataset_items_org_dataset
  foreign key (org_id, dataset_id) references datasets (org_id, id) on delete cascade;

alter table prompts drop constraint prompts_project_id_fkey;
alter table prompts add constraint fk_prompts_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table prompt_versions drop constraint prompt_versions_prompt_id_fkey;
alter table prompt_versions add constraint fk_prompt_versions_org_prompt
  foreign key (org_id, prompt_id) references prompts (org_id, id) on delete cascade;

alter table prompt_labels drop constraint prompt_labels_prompt_id_fkey;
alter table prompt_labels add constraint fk_prompt_labels_org_prompt
  foreign key (org_id, prompt_id) references prompts (org_id, id) on delete cascade;
alter table prompt_labels drop constraint prompt_labels_prompt_version_id_fkey;
alter table prompt_labels add constraint fk_prompt_labels_org_prompt_version
  foreign key (org_id, prompt_version_id) references prompt_versions (org_id, id) on delete cascade;

alter table annotation_queues drop constraint annotation_queues_project_id_fkey;
alter table annotation_queues add constraint fk_annotation_queues_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table annotation_items drop constraint annotation_items_queue_id_fkey;
alter table annotation_items add constraint fk_annotation_items_org_queue
  foreign key (org_id, queue_id) references annotation_queues (org_id, id) on delete cascade;
alter table annotation_items drop constraint annotation_items_trial_id_fkey;
alter table annotation_items add constraint fk_annotation_items_org_trial
  foreign key (org_id, trial_id) references trials (org_id, id) on delete cascade;

alter table annotation_labels drop constraint annotation_labels_item_id_fkey;
alter table annotation_labels add constraint fk_annotation_labels_org_item
  foreign key (org_id, item_id) references annotation_items (org_id, id) on delete cascade;

alter table online_evaluators drop constraint online_evaluators_project_id_fkey;
alter table online_evaluators add constraint fk_online_evaluators_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table online_evaluators drop constraint online_evaluators_judge_id_fkey;
alter table online_evaluators add constraint fk_online_evaluators_org_judge
  foreign key (org_id, judge_id) references judges (org_id, id)
  on delete set null (judge_id);

alter table slos drop constraint slos_project_id_fkey;
alter table slos add constraint fk_slos_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table slos drop constraint slos_target_id_fkey;
alter table slos add constraint fk_slos_org_target
  foreign key (org_id, target_id) references targets (org_id, id) on delete cascade;

alter table alerts drop constraint alerts_project_id_fkey;
alter table alerts add constraint fk_alerts_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table alerts drop constraint alerts_slo_id_fkey;
alter table alerts add constraint fk_alerts_org_slo
  foreign key (org_id, slo_id) references slos (org_id, id) on delete cascade;

alter table webhooks drop constraint webhooks_project_id_fkey;
alter table webhooks add constraint fk_webhooks_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table webhook_deliveries drop constraint webhook_deliveries_webhook_id_fkey;
alter table webhook_deliveries add constraint fk_webhook_deliveries_org_webhook
  foreign key (org_id, webhook_id) references webhooks (org_id, id) on delete cascade;

alter table redteam_scans drop constraint redteam_scans_project_id_fkey;
alter table redteam_scans add constraint fk_redteam_scans_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;
alter table redteam_scans drop constraint redteam_scans_target_id_fkey;
alter table redteam_scans add constraint fk_redteam_scans_org_target
  foreign key (org_id, target_id) references targets (org_id, id) on delete cascade;
alter table redteam_scans drop constraint redteam_scans_run_id_fkey;
alter table redteam_scans add constraint fk_redteam_scans_org_run
  foreign key (org_id, run_id) references runs (org_id, id)
  on delete set null (run_id);

alter table redteam_findings drop constraint redteam_findings_scan_id_fkey;
alter table redteam_findings add constraint fk_redteam_findings_org_scan
  foreign key (org_id, scan_id) references redteam_scans (org_id, id) on delete cascade;
alter table redteam_findings drop constraint redteam_findings_trial_id_fkey;
alter table redteam_findings add constraint fk_redteam_findings_org_trial
  foreign key (org_id, trial_id) references trials (org_id, id)
  on delete set null (trial_id);

alter table audit_events drop constraint audit_events_project_id_fkey;
alter table audit_events add constraint fk_audit_events_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table jobs drop constraint jobs_project_id_fkey;
alter table jobs add constraint fk_jobs_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

-- ---- Parents that may be platform rows: check them with RLS in force --------------------------
--
-- Not security definer: the lookup must see only what the caller may see, so another tenant's id
-- raises a foreign key violation just as a missing id does.

create or replace function hyperion_check_suite_parent() returns trigger
language plpgsql set search_path = public as $$
declare
  parent_id uuid := (to_jsonb(new) ->> TG_ARGV[0])::uuid;
  parent_org uuid;
begin
  if parent_id is null then
    return new;
  end if;
  select s.org_id into parent_org from suites s where s.id = parent_id;
  if not found then
    raise exception 'parent suite is not visible to this tenant'
      using errcode = 'foreign_key_violation';
  end if;
  if parent_org is not null and (new.org_id is null or parent_org <> new.org_id) then
    raise exception 'parent suite belongs to another tenant'
      using errcode = 'foreign_key_violation';
  end if;
  return new;
end
$$;

create or replace function hyperion_check_case_parent() returns trigger
language plpgsql set search_path = public as $$
declare
  parent_id uuid := (to_jsonb(new) ->> TG_ARGV[0])::uuid;
  parent_org uuid;
begin
  if parent_id is null then
    return new;
  end if;
  select c.org_id into parent_org from cases c where c.id = parent_id;
  if not found then
    raise exception 'parent case is not visible to this tenant'
      using errcode = 'foreign_key_violation';
  end if;
  if parent_org is not null and (new.org_id is null or parent_org <> new.org_id) then
    raise exception 'parent case belongs to another tenant'
      using errcode = 'foreign_key_violation';
  end if;
  return new;
end
$$;

-- ---- Legacy rows the triggers would reject --------------------------------------------------
--
-- The composite foreign keys above fail on their own, but these references are only checked by
-- the triggers below. A database that already holds such a row must fail here, naming the table
-- and column, instead of coming up with a tenant able to read another tenant's parent. A platform
-- parent (`org_id IS NULL`) stays legal wherever the triggers allow it.

do $$
declare
  bad record;
begin
  select * into bad from (
    select 'suites' as tbl, 'parent_suite_id' as col, s.id as row_id
    from suites s join suites p on p.id = s.parent_suite_id
    where p.org_id is not null and (s.org_id is null or s.org_id <> p.org_id)
    union all
    select 'cases', 'suite_id', c.id
    from cases c join suites p on p.id = c.suite_id
    where p.org_id is not null and (c.org_id is null or c.org_id <> p.org_id)
    union all
    select 'case_opt_outs', 'suite_id', o.id
    from case_opt_outs o join suites p on p.id = o.suite_id
    where p.org_id is not null and p.org_id <> o.org_id
    union all
    select 'case_opt_outs', 'case_id', o.id
    from case_opt_outs o join cases p on p.id = o.case_id
    where p.org_id is not null and p.org_id <> o.org_id
    union all
    select 'runs', 'suite_id', r.id
    from runs r join suites p on p.id = r.suite_id
    where p.org_id is not null and p.org_id <> r.org_id
    union all
    select 'feedback', 'case_id', f.id
    from feedback f join cases p on p.id = f.case_id
    where p.org_id is not null and p.org_id <> f.org_id
    union all
    select 'redteam_scans', 'suite_id', sc.id
    from redteam_scans sc join suites p on p.id = sc.suite_id
    where p.org_id is not null and p.org_id <> sc.org_id
  ) bad_rows
  limit 1;
  if found then
    raise exception 'row % in %.% references a parent in another org',
      bad.row_id, bad.tbl, bad.col
      using errcode = 'integrity_constraint_violation';
  end if;
end
$$;

create trigger check_suite_parent before insert or update of parent_suite_id on suites
  for each row execute function hyperion_check_suite_parent('parent_suite_id');
create trigger check_suite_parent before insert or update of suite_id on cases
  for each row execute function hyperion_check_suite_parent('suite_id');
create trigger check_suite_parent before insert or update of suite_id on case_opt_outs
  for each row execute function hyperion_check_suite_parent('suite_id');
create trigger check_case_parent before insert or update of case_id on case_opt_outs
  for each row execute function hyperion_check_case_parent('case_id');
create trigger check_suite_parent before insert or update of suite_id on runs
  for each row execute function hyperion_check_suite_parent('suite_id');
create trigger check_case_parent before insert or update of case_id on feedback
  for each row execute function hyperion_check_case_parent('case_id');
create trigger check_suite_parent before insert or update of suite_id on redteam_scans
  for each row execute function hyperion_check_suite_parent('suite_id');

-- ---- Idempotency reservation ----------------------------------------------------------------
-- A row with a null response is a reservation held by one in-flight request.

alter table idempotency_keys alter column response_status drop not null;
alter table idempotency_keys alter column response_body drop not null;

-- ---- Job leases -----------------------------------------------------------------------------
-- Completion and heartbeats are fenced by the worker holding the lease; a requeued job therefore
-- ignores the worker that held it before. A cancelled job is never running, so it stays cancelled.
-- The worker must call heartbeat more often than the stale_seconds passed to requeue_stale.

create or replace function hyperion_requeue_stale_jobs(p_stale_seconds integer)
returns integer
language plpgsql security definer set search_path = public as $$
declare n integer;
begin
  update jobs
  set status = case when attempts >= max_attempts then 'failed' else 'queued' end,
      locked_at = null, locked_by = null,
      last_error = coalesce(last_error, 'worker stopped responding')
  where status = 'running' and locked_at < now() - make_interval(secs => p_stale_seconds);
  get diagnostics n = row_count;
  return n;
end
$$;

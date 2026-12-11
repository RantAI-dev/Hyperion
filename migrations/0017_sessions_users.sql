-- M8-d2: online evaluators over a whole conversation, session scores, and the end-user view.
--
-- 1. An online evaluator scores either one trace (`trace`, every existing row) or a whole session
--    (`session`). A session is scored once it has been idle for `session_idle_minutes`; the value
--    is meaningless for a trace evaluator, so the API refuses it there rather than the table.
-- 2. A score points at a trial, a trace or a session. A session score has `session_id` and no
--    `trace_id`. One evaluator keeps at most one score per session, replaced when the conversation
--    grows, so the uniqueness is on the pair and not on the metric as trace scores are.
-- 3. The users list groups a project's traces by `external_user_id` within a time window; the
--    partial index keeps that scan on its own rows instead of the project's whole history.

alter table online_evaluators
  add column scope text not null default 'trace' check (scope in ('trace', 'session')),
  add column session_idle_minutes integer not null default 30
    check (session_idle_minutes between 5 and 1440);

comment on column online_evaluators.scope is
  'trace: score each sampled trace. session: score the conversation once it has been idle.';
comment on column online_evaluators.session_idle_minutes is
  'Minutes without a new trace before a session evaluator runs; 5-1440, ignored for trace scope.';

alter table scores add column session_id text;

comment on column scores.session_id is
  'Set on a session score; a session score has no trace_id, a trace score has no session_id.';

alter table scores drop constraint scores_check;
alter table scores add constraint scores_target_check
  check (trial_id is not null or trace_id is not null or session_id is not null);

-- A session score is replaced, not duplicated, when the conversation grows; the metric is part of
-- the row, so a changed assertion updates it in place.
create unique index uq_scores_online_evaluator_session
  on scores (online_evaluator_id, session_id)
  where online_evaluator_id is not null and session_id is not null;

create index idx_scores_project_id_session_id
  on scores (project_id, session_id)
  where session_id is not null;

create index idx_traces_project_id_external_user_id_started_at
  on traces (project_id, external_user_id, started_at)
  where external_user_id is not null;

-- The scheduler finds every project with a session evaluator across tenants before it opens one
-- tenant transaction, like the SLO and trace-evaluator lookups.
create or replace function hyperion_projects_with_session_evaluators()
returns table (org_id uuid, project_id uuid)
language sql stable security definer set search_path = public as $$
  select distinct e.org_id, e.project_id
  from online_evaluators e
  where e.is_enabled and e.scope = 'session'
$$;

revoke all on function hyperion_projects_with_session_evaluators() from public;
grant execute on function hyperion_projects_with_session_evaluators() to hyperion_app;

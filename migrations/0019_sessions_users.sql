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
-- 4. `online_session_evals` is the per-(evaluator, session) watermark: the newest trace arrival
--    the worker has handled, and what it did with it. It is what makes a due session not queued
--    again until a newer trace arrives, and what keeps a mid-scoring arrival from being lost.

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
create unique index uq_scores_online_evaluator_id_session_id
  on scores (online_evaluator_id, session_id)
  where online_evaluator_id is not null and session_id is not null;

create index idx_scores_project_id_session_id
  on scores (project_id, session_id)
  where session_id is not null;

create index idx_traces_project_id_external_user_id_started_at
  on traces (project_id, external_user_id, started_at)
  where external_user_id is not null;

-- The session scheduler only looks at trace arrivals (not client start times) inside an evaluator's
-- idle window plus a one-day lookback; this is the range it scans, covering the session id.
create index idx_traces_project_id_created_at_session_id
  on traces (project_id, created_at, session_id)
  where session_id is not null;

-- A parent key for the state table below: a foreign key runs outside RLS, so it must carry org_id.
alter table online_evaluators add constraint uq_online_evaluators_org_id_id unique (org_id, id);

create table online_session_evals (
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null,
  online_evaluator_id uuid not null,
  session_id text not null,
  -- The newest `traces.created_at` the worker read for this session, whether it scored, skipped or
  -- failed. A later arrival is greater, so the session is due again; a mid-scoring arrival is not
  -- swallowed by a score written after it.
  through_created_at timestamptz not null,
  -- How many of the session's traces the worker read. A transaction that started before the read
  -- but committed after it can have an older `created_at`; the count still rises.
  through_trace_count integer not null check (through_trace_count >= 0),
  outcome text not null check (outcome in ('scored', 'skipped', 'failed')),
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  primary key (online_evaluator_id, session_id),
  constraint fk_online_session_evals_org_project
    foreign key (org_id, project_id) references projects (org_id, id) on delete cascade,
  constraint fk_online_session_evals_org_evaluator
    foreign key (org_id, online_evaluator_id) references online_evaluators (org_id, id)
    on delete cascade
);

comment on table online_session_evals is
  'Per (evaluator, session) watermark of the newest trace arrival handled, and the outcome.';
comment on column online_session_evals.through_created_at is
  'Newest traces.created_at read by the worker; a later arrival makes the session due again.';
comment on column online_session_evals.through_trace_count is
  'Traces read by the worker; a late commit with an older created_at still raises this.';

create index idx_online_session_evals_org_id_session_id
  on online_session_evals (org_id, session_id);
create index idx_online_session_evals_project_id_session_id
  on online_session_evals (project_id, session_id);

alter table online_session_evals enable row level security;
create policy tenant_isolation on online_session_evals
  using (org_id = hyperion_org_id()) with check (org_id = hyperion_org_id());
create trigger touch_updated_at before update on online_session_evals
  for each row execute function hyperion_touch_updated_at();
grant select, insert, update, delete on online_session_evals to hyperion_app;

-- The same decision the scheduler makes in SQL, so a session does not flip between ticks or between
-- the scheduler and the worker. The first 60 bits of md5(evaluatorId || ':' || sessionId) are mapped
-- to [0, 1) and compared with the evaluator's rate; 1 always scores and 0 never does. md5 is stable
-- across Postgres major versions, unlike the internal hash functions.
create or replace function hyperion_session_sample(
  p_online_evaluator_id uuid,
  p_session_id text,
  p_sample_rate double precision
) returns boolean
language sql immutable set search_path = public as $$
  select case
    when p_sample_rate >= 1.0 then true
    when p_sample_rate <= 0.0 then false
    else (('x' || substr(md5(p_online_evaluator_id::text || ':' || p_session_id), 1, 15))::bit(60)::bigint)::numeric
         / 1152921504606846976.0 < p_sample_rate
  end
$$;

revoke all on function hyperion_session_sample(uuid, text, double precision) from public;
grant execute on function hyperion_session_sample(uuid, text, double precision) to hyperion_app;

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

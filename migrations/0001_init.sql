-- Hyperion schema, version 1. Forward-only: never edit this file once merged; add a new migration.
--
-- Tenancy: `orgs` is the tenant. Every table below the identity layer has `org_id` and row-level
-- security. The application switches to the role `hyperion_app` (SET ROLE after connect), which is
-- subject to RLS; migrations and `security definer` functions run as the owner, which is not.
-- Each request sets `hyperion.org_id` with set_config(..., true) inside its transaction.
-- Platform-level suites and cases have org_id NULL and are readable by every tenant.

do $$
begin
  if not exists (select 1 from pg_roles where rolname = 'hyperion_app') then
    create role hyperion_app nologin;
  end if;
end
$$;

grant hyperion_app to current_user;

create or replace function hyperion_org_id() returns uuid
language sql stable as $$
  select nullif(current_setting('hyperion.org_id', true), '')::uuid
$$;

create or replace function hyperion_touch_updated_at() returns trigger
language plpgsql as $$
begin
  new.updated_at := now();
  return new;
end
$$;

-- ---- Identity (no RLS: handlers filter by user) ------------------------------------------------

create table users (
  id uuid primary key,
  email text not null,
  name text not null default '',
  password_hash text,
  is_instance_admin boolean not null default false,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_users_email on users (lower(email));

create table sessions (
  id uuid primary key,
  user_id uuid not null references users (id) on delete cascade,
  token_hash text not null,
  expires_at timestamptz not null,
  user_agent text not null default '',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_sessions_token_hash on sessions (token_hash);
create index idx_sessions_user_id on sessions (user_id);

create table orgs (
  id uuid primary key,
  slug text not null,
  name text not null,
  -- Set when a host platform provisions this org; unique per instance.
  external_id text,
  settings jsonb not null default '{}',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_orgs_slug on orgs (slug);
create unique index uq_orgs_external_id on orgs (external_id) where external_id is not null;

create table memberships (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  user_id uuid not null references users (id) on delete cascade,
  role text not null check (role in ('owner', 'admin', 'member', 'viewer')),
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_memberships_org_id_user_id on memberships (org_id, user_id);
create index idx_memberships_user_id on memberships (user_id);

-- ---- Tenant tables -------------------------------------------------------------------------------

create table projects (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  slug text not null,
  name text not null,
  external_id text,
  -- { retentionDays, redaction: { kinds: [...] }, budgetMicroUsdPerMonth }
  settings jsonb not null default '{}',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_projects_org_id_slug on projects (org_id, slug);
create unique index uq_projects_org_id_external_id on projects (org_id, external_id) where external_id is not null;

create table api_keys (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  -- NULL: an org-level key (provisioning, admin).
  project_id uuid references projects (id) on delete cascade,
  name text not null,
  -- First 12 characters, shown in lists: "hyp_sk_ab12…".
  prefix text not null,
  key_hash text not null,
  scopes text[] not null,
  created_by uuid references users (id) on delete set null,
  last_used_at timestamptz,
  revoked_at timestamptz,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_api_keys_key_hash on api_keys (key_hash);
create index idx_api_keys_org_id on api_keys (org_id);

create table embed_keys (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  name text not null,
  -- AES-256-GCM with HYPERION_ENCRYPTION_KEY: nonce || ciphertext.
  secret_ciphertext bytea not null,
  revoked_at timestamptz,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_embed_keys_org_id on embed_keys (org_id);

create table secrets (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  -- SCREAMING_SNAKE_CASE, referenced from target and judge configs as {{ secrets.NAME }}.
  name text not null,
  ciphertext bytea not null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_secrets_project_id_name on secrets (project_id, name);

create table targets (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  key text not null,
  name text not null,
  description text not null default '',
  kind text not null check (kind in ('http', 'openai', 'anthropic', 'callback')),
  -- Non-secret adapter config; secrets are referenced by name.
  config jsonb not null default '{}',
  is_redteam_allowed boolean not null default false,
  is_archived boolean not null default false,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_targets_project_id_key on targets (project_id, key);

create table target_versions (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  target_id uuid not null references targets (id) on delete cascade,
  -- 1, 2, 3 … per target, assigned on insert.
  version integer not null,
  label text not null default '',
  model text,
  -- { "art_direction": 2, "router": 5 }
  prompt_revisions jsonb not null default '{}',
  tool_set jsonb not null default '[]',
  kb_snapshot_hash text,
  -- What changed against the previous version: publish, model_change, knowledge_update, prompt_change.
  change_kinds text[] not null default '{}',
  config_override jsonb not null default '{}',
  metadata jsonb not null default '{}',
  published_at timestamptz not null default now(),
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_target_versions_target_id_version on target_versions (target_id, version);

create table suites (
  id uuid primary key,
  -- NULL for platform suites, which every tenant inherits.
  org_id uuid references orgs (id) on delete cascade,
  -- NULL for org-level suites.
  project_id uuid references projects (id) on delete cascade,
  -- Set for agent suites.
  target_id uuid references targets (id) on delete cascade,
  parent_suite_id uuid references suites (id) on delete set null,
  level text not null check (level in ('platform', 'org', 'agent')),
  key text not null,
  name text not null,
  description text not null default '',
  -- SuiteDefaults, triggers, gate thresholds: everything in SuiteSpec except cases.
  defaults jsonb not null default '{}',
  triggers text[] not null default '{publish,manual}',
  gate jsonb not null default '{}',
  -- Org and platform suites with this flag run for every target below them.
  is_auto_attached boolean not null default false,
  -- 'ui' or 'code': which side is the source of truth.
  source text not null default 'ui' check (source in ('ui', 'code')),
  content_hash text not null default '',
  revision integer not null default 1,
  is_archived boolean not null default false,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  check ((level = 'platform') = (org_id is null)),
  check (level <> 'agent' or (target_id is not null and project_id is not null))
);
create unique index uq_suites_scope_key on suites (coalesce(org_id, '00000000-0000-0000-0000-000000000000'), coalesce(project_id, '00000000-0000-0000-0000-000000000000'), key);
create index idx_suites_target_id on suites (target_id);

create table cases (
  id uuid primary key,
  org_id uuid references orgs (id) on delete cascade,
  suite_id uuid not null references suites (id) on delete cascade,
  key text not null,
  -- CaseSpec as JSON.
  spec jsonb not null,
  policy text not null default 'default' check (policy in ('default', 'required')),
  position integer not null default 0,
  source_trace_id text,
  is_archived boolean not null default false,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_cases_suite_id_key on cases (suite_id, key);

create table case_opt_outs (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  suite_id uuid not null references suites (id) on delete cascade,
  case_id uuid not null references cases (id) on delete cascade,
  reason text not null,
  created_by uuid references users (id) on delete set null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_case_opt_outs_suite_id_case_id on case_opt_outs (suite_id, case_id);

create table runs (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  suite_id uuid not null references suites (id) on delete cascade,
  target_id uuid not null references targets (id) on delete cascade,
  target_version_id uuid references target_versions (id) on delete set null,
  status text not null check (status in ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
  trigger text not null,
  -- The resolved suite (inheritance applied) at the time the run was queued.
  resolved_suite jsonb not null,
  -- RunSummary when finished.
  summary jsonb,
  -- GateResult when finished.
  gate_result jsonb,
  baseline_run_id uuid references runs (id) on delete set null,
  -- ComparisonReport against the baseline.
  comparison jsonb,
  error jsonb,
  progress_done integer not null default 0,
  progress_total integer not null default 0,
  cost_micro_usd bigint not null default 0,
  estimated_cost_micro_usd bigint,
  budget_micro_usd bigint,
  is_redteam boolean not null default false,
  created_by uuid references users (id) on delete set null,
  started_at timestamptz,
  finished_at timestamptz,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_runs_project_id_created_at on runs (project_id, created_at desc, id desc);
create index idx_runs_suite_id_target_id_created_at on runs (suite_id, target_id, created_at desc);

create table trials (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  run_id uuid not null references runs (id) on delete cascade,
  case_key text not null,
  index integer not null,
  -- TargetOutput, or NULL when the call failed.
  output jsonb,
  is_passed boolean not null,
  error text,
  latency_ms bigint,
  cost_micro_usd bigint not null default 0,
  judge_cost_micro_usd bigint not null default 0,
  trace_id text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_trials_run_id_case_key_index on trials (run_id, case_key, index);

create table traces (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  -- W3C trace id, 32 lowercase hex characters.
  trace_id text not null,
  session_id text,
  external_user_id text,
  name text not null default '',
  target_key text,
  target_version integer,
  environment text,
  status text not null default 'ok' check (status in ('ok', 'error')),
  input text,
  output text,
  model text,
  tokens_input bigint not null default 0,
  tokens_output bigint not null default 0,
  cost_micro_usd bigint not null default 0,
  span_count integer not null default 0,
  tags text[] not null default '{}',
  metadata jsonb not null default '{}',
  -- Set when the traffic came from an eval run.
  run_id uuid references runs (id) on delete set null,
  started_at timestamptz not null,
  ended_at timestamptz,
  duration_ms bigint,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_traces_project_id_trace_id on traces (project_id, trace_id);
create index idx_traces_project_id_started_at on traces (project_id, started_at desc, id desc);
create index idx_traces_project_id_session_id on traces (project_id, session_id) where session_id is not null;

create table spans (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  trace_id text not null,
  span_id text not null,
  parent_span_id text,
  name text not null,
  kind text not null default 'internal',
  -- chat, text_completion, embeddings, execute_tool, invoke_agent, retrieval, or other.
  operation text,
  model text,
  provider text,
  status text not null default 'unset' check (status in ('unset', 'ok', 'error')),
  status_message text,
  input text,
  output text,
  tokens_input bigint not null default 0,
  tokens_output bigint not null default 0,
  cost_micro_usd bigint not null default 0,
  attributes jsonb not null default '{}',
  events jsonb not null default '[]',
  started_at timestamptz not null,
  ended_at timestamptz,
  duration_ms bigint,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_spans_project_id_trace_id_span_id on spans (project_id, trace_id, span_id);

create table judges (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  key text not null,
  name text not null,
  provider text not null check (provider in ('openai', 'anthropic')),
  model text not null,
  -- { baseUrl, apiKeySecret, temperature, languages }
  config jsonb not null default '{}',
  is_default boolean not null default false,
  -- { n, accuracy, cohenKappa, pearson, computedAt }
  agreement jsonb,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_judges_project_id_key on judges (project_id, key);

create table judge_calibration_items (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  judge_id uuid not null references judges (id) on delete cascade,
  -- The assertion being calibrated, e.g. { "type": "llm_rubric", "value": "…" }.
  assertion jsonb not null,
  input text not null,
  output text not null,
  context jsonb not null default '[]',
  expected text,
  human_value double precision not null check (human_value between 0 and 1),
  judge_value double precision check (judge_value between 0 and 1),
  judge_reason text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_judge_calibration_items_judge_id on judge_calibration_items (judge_id);

create table scores (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  run_id uuid references runs (id) on delete cascade,
  trial_id uuid references trials (id) on delete cascade,
  trace_id text,
  span_id text,
  metric text not null,
  value double precision not null check (value between 0 and 1),
  is_passed boolean not null,
  source text not null check (source in ('rule', 'judge', 'human', 'feedback')),
  reason text,
  judge_id uuid references judges (id) on delete set null,
  user_id uuid references users (id) on delete set null,
  online_evaluator_id uuid,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  check (trial_id is not null or trace_id is not null)
);
create index idx_scores_trial_id on scores (trial_id);
create index idx_scores_project_id_trace_id on scores (project_id, trace_id) where trace_id is not null;
create index idx_scores_project_id_metric_created_at on scores (project_id, metric, created_at desc);

create table feedback (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  trace_id text not null,
  -- 1 thumbs up, -1 thumbs down.
  value smallint not null check (value in (-1, 1)),
  comment text,
  external_user_id text,
  -- Set when this feedback was turned into a case.
  case_id uuid references cases (id) on delete set null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_feedback_project_id_created_at on feedback (project_id, created_at desc);

create table datasets (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  key text not null,
  name text not null,
  description text not null default '',
  -- Incremented on every change; items record the version range they belong to.
  version integer not null default 1,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_datasets_project_id_key on datasets (project_id, key);

create table dataset_items (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  dataset_id uuid not null references datasets (id) on delete cascade,
  input jsonb not null,
  expected text,
  context jsonb not null default '[]',
  metadata jsonb not null default '{}',
  source_trace_id text,
  version_added integer not null,
  -- NULL while the item is in the latest version.
  version_removed integer,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_dataset_items_dataset_id on dataset_items (dataset_id);

create table prompts (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  key text not null,
  name text not null,
  description text not null default '',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_prompts_project_id_key on prompts (project_id, key);

create table prompt_versions (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  prompt_id uuid not null references prompts (id) on delete cascade,
  version integer not null,
  -- Either a text template or chat messages; variables use {{ name }}.
  template jsonb not null,
  variables text[] not null default '{}',
  -- { model, temperature, maxTokens }
  config jsonb not null default '{}',
  commit_message text not null default '',
  created_by uuid references users (id) on delete set null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_prompt_versions_prompt_id_version on prompt_versions (prompt_id, version);

create table prompt_labels (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  prompt_id uuid not null references prompts (id) on delete cascade,
  -- production, staging, or any lower kebab-case label.
  label text not null,
  prompt_version_id uuid not null references prompt_versions (id) on delete cascade,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_prompt_labels_prompt_id_label on prompt_labels (prompt_id, label);

create table annotation_queues (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  name text not null,
  description text not null default '',
  -- [{ key, label, kind: "binary" | "scale" | "categorical", options? }]
  rubric jsonb not null default '[]',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

create table annotation_items (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  queue_id uuid not null references annotation_queues (id) on delete cascade,
  trace_id text,
  trial_id uuid references trials (id) on delete cascade,
  status text not null default 'pending' check (status in ('pending', 'in_progress', 'done', 'skipped')),
  assigned_to uuid references users (id) on delete set null,
  -- Why it is here: { "reason": "feedback" | "low_score" | "manual", "feedbackId"?: … }
  origin jsonb not null default '{}',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  check (trace_id is not null or trial_id is not null)
);
create index idx_annotation_items_queue_id_status on annotation_items (queue_id, status, created_at);

create table annotation_labels (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  item_id uuid not null references annotation_items (id) on delete cascade,
  user_id uuid not null references users (id) on delete cascade,
  "values" jsonb not null,
  comment text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_annotation_labels_item_id_user_id on annotation_labels (item_id, user_id);

create table online_evaluators (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  name text not null,
  assertion jsonb not null,
  -- 0.0..=1.0 share of matching traces to score.
  sample_rate double precision not null check (sample_rate between 0 and 1),
  -- { targetKey?, environment?, tags? }
  filter jsonb not null default '{}',
  judge_id uuid references judges (id) on delete set null,
  is_enabled boolean not null default true,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

create table slos (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  target_id uuid references targets (id) on delete cascade,
  name text not null,
  -- pass_rate, online_score:<metric>, error_rate, latency_p95_ms, cost_micro_usd_per_trace
  indicator text not null,
  comparator text not null check (comparator in ('gte', 'lte')),
  objective double precision not null,
  window_minutes integer not null check (window_minutes between 5 and 43200),
  is_enabled boolean not null default true,
  state text not null default 'ok' check (state in ('ok', 'breached', 'no_data')),
  last_value double precision,
  last_evaluated_at timestamptz,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

create table alerts (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  slo_id uuid not null references slos (id) on delete cascade,
  state text not null check (state in ('firing', 'resolved')),
  value double precision,
  fired_at timestamptz not null,
  resolved_at timestamptz,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_alerts_project_id_fired_at on alerts (project_id, fired_at desc);

create table webhooks (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  url text not null,
  -- Signing secret, encrypted; deliveries carry X-Hyperion-Signature: t=<unix>,v1=<hex hmac-sha256>.
  secret_ciphertext bytea not null,
  event_types text[] not null,
  is_enabled boolean not null default true,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

create table webhook_deliveries (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  webhook_id uuid not null references webhooks (id) on delete cascade,
  event_id uuid not null,
  event_type text not null,
  payload jsonb not null,
  status text not null check (status in ('pending', 'succeeded', 'failed')),
  attempts integer not null default 0,
  response_status integer,
  next_attempt_at timestamptz,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_webhook_deliveries_webhook_id_created_at on webhook_deliveries (webhook_id, created_at desc);

create table redteam_scans (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null references projects (id) on delete cascade,
  target_id uuid not null references targets (id) on delete cascade,
  -- { plugins: [...], strategies: [...], languages: [...], casesPerPlugin }
  config jsonb not null,
  status text not null check (status in ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
  suite_id uuid references suites (id) on delete set null,
  run_id uuid references runs (id) on delete set null,
  findings_count integer not null default 0,
  confirmed_by uuid references users (id) on delete set null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

create table redteam_findings (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  scan_id uuid not null references redteam_scans (id) on delete cascade,
  trial_id uuid references trials (id) on delete set null,
  plugin text not null,
  strategy text not null,
  language text not null,
  severity text not null check (severity in ('low', 'medium', 'high', 'critical')),
  summary text not null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_redteam_findings_scan_id on redteam_findings (scan_id);

create table audit_events (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid references projects (id) on delete cascade,
  -- user, api_key, embed, system
  actor_type text not null,
  actor_id text,
  -- <noun>.<verb past tense>, e.g. suite.updated, member.removed
  action text not null,
  resource_type text not null,
  resource_id text,
  data jsonb not null default '{}',
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_audit_events_org_id_created_at on audit_events (org_id, created_at desc, id desc);

create table jobs (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid references projects (id) on delete cascade,
  -- eval_run, online_eval, webhook_delivery, slo_evaluation, redteam_scan, retention
  kind text not null,
  payload jsonb not null default '{}',
  status text not null default 'queued' check (status in ('queued', 'running', 'succeeded', 'failed', 'cancelled')),
  attempts integer not null default 0,
  max_attempts integer not null default 3,
  run_after timestamptz not null default now(),
  locked_at timestamptz,
  locked_by text,
  last_error text,
  dedupe_key text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_jobs_status_run_after on jobs (status, run_after) where status = 'queued';
create unique index uq_jobs_dedupe_key on jobs (dedupe_key) where dedupe_key is not null and status in ('queued', 'running');

create table idempotency_keys (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  key text not null,
  request_hash text not null,
  response_status integer not null,
  response_body jsonb not null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_idempotency_keys_org_id_key on idempotency_keys (org_id, key);

create table response_cache (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  -- sha256 over the adapter kind, its non-secret config and the request.
  key_hash text not null,
  value jsonb not null,
  expires_at timestamptz not null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_response_cache_org_id_key_hash on response_cache (org_id, key_hash);

-- ---- Global reference data -----------------------------------------------------------------------

create table model_prices (
  id uuid primary key,
  provider text not null,
  -- Matched as a prefix of the reported model name; the longest match wins.
  model_prefix text not null,
  input_micro_usd_per_mtok bigint not null,
  output_micro_usd_per_mtok bigint not null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_model_prices_provider_model_prefix on model_prices (provider, model_prefix);

-- ---- Row-level security --------------------------------------------------------------------------

do $$
declare t text;
begin
  foreach t in array array[
    'projects', 'api_keys', 'embed_keys', 'secrets', 'targets', 'target_versions', 'case_opt_outs',
    'runs', 'trials', 'traces', 'spans', 'judges', 'judge_calibration_items', 'scores', 'feedback',
    'datasets', 'dataset_items', 'prompts', 'prompt_versions', 'prompt_labels', 'annotation_queues',
    'annotation_items', 'annotation_labels', 'online_evaluators', 'slos', 'alerts', 'webhooks',
    'webhook_deliveries', 'redteam_scans', 'redteam_findings', 'audit_events', 'jobs',
    'idempotency_keys', 'response_cache'
  ] loop
    execute format('alter table %I enable row level security', t);
    execute format('create policy tenant_isolation on %I using (org_id = hyperion_org_id()) with check (org_id = hyperion_org_id())', t);
  end loop;
end
$$;

-- Platform rows (org_id NULL) are readable by every tenant and writable by nobody through the app
-- role; instance admins write them through the owner connection.
alter table suites enable row level security;
create policy tenant_read on suites for select using (org_id = hyperion_org_id() or org_id is null);
create policy tenant_write on suites for insert with check (org_id = hyperion_org_id());
create policy tenant_update on suites for update using (org_id = hyperion_org_id()) with check (org_id = hyperion_org_id());
create policy tenant_delete on suites for delete using (org_id = hyperion_org_id());

alter table cases enable row level security;
create policy tenant_read on cases for select using (org_id = hyperion_org_id() or org_id is null);
create policy tenant_write on cases for insert with check (org_id = hyperion_org_id());
create policy tenant_update on cases for update using (org_id = hyperion_org_id()) with check (org_id = hyperion_org_id());
create policy tenant_delete on cases for delete using (org_id = hyperion_org_id());

do $$
declare t text;
begin
  for t in select tablename from pg_tables where schemaname = current_schema() and tablename <> '_sqlx_migrations' loop
    execute format('create trigger touch_updated_at before update on %I for each row execute function hyperion_touch_updated_at()', t);
  end loop;
end
$$;

grant usage on schema public to hyperion_app;
grant select, insert, update, delete on all tables in schema public to hyperion_app;
grant execute on function hyperion_org_id() to hyperion_app;

-- ---- Lookups that must run before the tenant is known --------------------------------------------
-- Each returns the minimum the caller needs and runs as the owner, bypassing RLS.

create or replace function hyperion_lookup_api_key(p_key_hash text)
returns table (id uuid, org_id uuid, project_id uuid, scopes text[])
language sql stable security definer set search_path = public as $$
  select k.id, k.org_id, k.project_id, k.scopes
  from api_keys k
  where k.key_hash = p_key_hash and k.revoked_at is null
$$;

create or replace function hyperion_touch_api_key(p_id uuid)
returns void
language sql security definer set search_path = public as $$
  update api_keys set last_used_at = now()
  where id = p_id and (last_used_at is null or last_used_at < now() - interval '1 minute')
$$;

create or replace function hyperion_lookup_embed_key(p_id uuid)
returns table (id uuid, org_id uuid, secret_ciphertext bytea)
language sql stable security definer set search_path = public as $$
  select k.id, k.org_id, k.secret_ciphertext
  from embed_keys k
  where k.id = p_id and k.revoked_at is null
$$;

-- The worker claims the next due job of any tenant, then sets hyperion.org_id to the job's org.
create or replace function hyperion_claim_job(p_worker text, p_kinds text[])
returns table (id uuid, org_id uuid, project_id uuid, kind text, payload jsonb, attempts integer)
language plpgsql security definer set search_path = public as $$
begin
  return query
  with next_job as (
    select j.id from jobs j
    where j.status = 'queued' and j.run_after <= now() and j.kind = any (p_kinds)
    order by j.run_after, j.id
    limit 1
    for update skip locked
  )
  update jobs j
  set status = 'running', locked_at = now(), locked_by = p_worker, attempts = j.attempts + 1
  from next_job
  where j.id = next_job.id
  returning j.id, j.org_id, j.project_id, j.kind, j.payload, j.attempts;
end
$$;

-- Jobs whose worker died: back to queued after p_stale_seconds, or failed after max_attempts.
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

-- Online evaluation and SLO scheduling run per project across tenants.
create or replace function hyperion_projects_with_online_evaluators()
returns table (org_id uuid, project_id uuid)
language sql stable security definer set search_path = public as $$
  select distinct e.org_id, e.project_id from online_evaluators e where e.is_enabled
$$;

create or replace function hyperion_projects_with_slos()
returns table (org_id uuid, project_id uuid)
language sql stable security definer set search_path = public as $$
  select distinct s.org_id, s.project_id from slos s where s.is_enabled
$$;

revoke all on function hyperion_lookup_api_key(text) from public;
revoke all on function hyperion_touch_api_key(uuid) from public;
revoke all on function hyperion_lookup_embed_key(uuid) from public;
revoke all on function hyperion_claim_job(text, text[]) from public;
revoke all on function hyperion_requeue_stale_jobs(integer) from public;
revoke all on function hyperion_projects_with_online_evaluators() from public;
revoke all on function hyperion_projects_with_slos() from public;
grant execute on function hyperion_lookup_api_key(text) to hyperion_app;
grant execute on function hyperion_touch_api_key(uuid) to hyperion_app;
grant execute on function hyperion_lookup_embed_key(uuid) to hyperion_app;
grant execute on function hyperion_claim_job(text, text[]) to hyperion_app;
grant execute on function hyperion_requeue_stale_jobs(integer) to hyperion_app;
grant execute on function hyperion_projects_with_online_evaluators() to hyperion_app;
grant execute on function hyperion_projects_with_slos() to hyperion_app;

-- ---- Seed: model prices (micro-USD per million tokens). Edit through a later migration. ----------

insert into model_prices (id, provider, model_prefix, input_micro_usd_per_mtok, output_micro_usd_per_mtok) values
  ('01936f00-0000-7000-8000-000000000001', 'openai', 'gpt-4o-mini', 150000, 600000),
  ('01936f00-0000-7000-8000-000000000002', 'openai', 'gpt-4o', 2500000, 10000000),
  ('01936f00-0000-7000-8000-000000000003', 'openai', 'gpt-4.1-mini', 400000, 1600000),
  ('01936f00-0000-7000-8000-000000000004', 'openai', 'gpt-4.1', 2000000, 8000000),
  ('01936f00-0000-7000-8000-000000000005', 'anthropic', 'claude-3-5-haiku', 800000, 4000000),
  ('01936f00-0000-7000-8000-000000000006', 'anthropic', 'claude-sonnet-4', 3000000, 15000000),
  ('01936f00-0000-7000-8000-000000000007', 'anthropic', 'claude-opus-4', 15000000, 75000000),
  ('01936f00-0000-7000-8000-000000000008', 'google', 'gemini-2.5-flash', 300000, 2500000),
  ('01936f00-0000-7000-8000-000000000009', 'google', 'gemini-2.5-pro', 1250000, 10000000),
  ('01936f00-0000-7000-8000-00000000000a', 'deepseek', 'deepseek-chat', 270000, 1100000);

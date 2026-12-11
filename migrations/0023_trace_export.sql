-- M9-c: scheduled export of traces and spans to S3-compatible storage.
--
-- 1. A destination is one bucket and prefix a project exports to, on a schedule. The two
--    credentials are sealed with HYPERION_ENCRYPTION_KEY and never leave the server.
-- 2. `watermark` is the start of the next unexported window. The worker moves it only after both
--    the traces object and the spans object of that window were uploaded, so a failed upload leaves
--    the window to be retried rather than skipped.
-- 3. `last_error` is a short fixed sentence for the UI, never an upstream body or SQL. It is set
--    when the queue gives up on a job; `last_exported_at` is the last success.
-- 4. The export reads rows by `created_at`, so each table gets the index that range scan needs.

create table trace_export_destinations (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null,
  -- Scheme, host and optional port only; the bucket and key are appended by the worker.
  endpoint text not null,
  region text not null,
  bucket text not null,
  -- Lower-kebab path below the bucket, without a leading or trailing slash. Empty is allowed.
  prefix text not null default '',
  access_key_id_ciphertext bytea not null,
  secret_access_key_ciphertext bytea not null,
  -- MinIO and several S3-compatible services need `endpoint/bucket/key` rather than a host per bucket.
  path_style boolean not null default false,
  schedule text not null check (schedule in ('hourly', 'daily')),
  is_enabled boolean not null default true,
  -- The next unexported window starts here; moved forward only after both uploads succeed.
  watermark timestamptz not null,
  last_exported_at timestamptz,
  last_error text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  constraint fk_trace_export_destinations_org_project
    foreign key (org_id, project_id) references projects (org_id, id) on delete cascade
);

comment on table trace_export_destinations is
  'Per-project S3-compatible export target: credentials, schedule and the next unexported window.';
comment on column trace_export_destinations.watermark is
  'Start of the next window to export; the worker advances it only after both objects upload.';
comment on column trace_export_destinations.last_error is
  'A short fixed sentence for the UI when the queue gave up; never an upstream body.';

create index idx_trace_export_destinations_project_id_created_at
  on trace_export_destinations (project_id, created_at desc, id desc);
create index idx_trace_export_destinations_org_id_enabled
  on trace_export_destinations (org_id, project_id)
  where is_enabled;

alter table trace_export_destinations enable row level security;
create policy tenant_isolation on trace_export_destinations
  using (org_id = hyperion_org_id()) with check (org_id = hyperion_org_id());
create trigger touch_updated_at before update on trace_export_destinations
  for each row execute function hyperion_touch_updated_at();
grant select, insert, update, delete on trace_export_destinations to hyperion_app;

-- The export window filters on `created_at`, not `started_at`: a trace whose root span arrives
-- late still belongs to the window it was stored in, and is never exported twice.
create index idx_traces_project_id_created_at on traces (project_id, created_at);
create index idx_spans_project_id_created_at on spans (project_id, created_at);

-- The scheduler finds every project with an enabled destination across tenants before it opens one
-- tenant transaction, like the SLO, trace-evaluator and session-evaluator lookups.
create or replace function hyperion_projects_with_trace_exports()
returns table (org_id uuid, project_id uuid)
language sql stable security definer set search_path = public as $$
  select distinct d.org_id, d.project_id
  from trace_export_destinations d
  where d.is_enabled
$$;

revoke all on function hyperion_projects_with_trace_exports() from public;
grant execute on function hyperion_projects_with_trace_exports() to hyperion_app;

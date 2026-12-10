-- Migration 0008, forward-only: guard policies, the checks a host product runs inline on a user
-- message (`stage = 'input'`) or on an agent answer (`stage = 'output'`) before it is delivered.
--
-- A policy holds a JSON array of rule assertions, the PII kinds to redact from the text it returns,
-- and what a failed check does (`block` or `flag`). Judged checks are refused by the API, because a
-- model call does not belong on the host's hot path.
--
-- Tenancy follows the other project-owned tables: row-level security on `org_id`, and a composite
-- foreign key so a row cannot name a project in another tenant.

create table guard_policies (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null,
  -- Lower kebab-case, unique per project; the host names it in the guard URL.
  key text not null,
  name text not null,
  stage text not null check (stage in ('input', 'output')),
  -- An array of hyperion assertion objects; validated by the API before it is stored.
  checks jsonb not null,
  -- PII kinds redacted from the returned text; empty means none.
  redact_kinds text[] not null default '{}',
  on_fail text not null check (on_fail in ('block', 'flag')),
  is_enabled boolean not null default true,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);

-- The guard route looks a policy up by project and key; this is also the uniqueness the API reports
-- as `409 conflict`. The partial index serves the hot path, which only ever reads enabled policies.
create unique index uq_guard_policies_project_id_key on guard_policies (project_id, key);
create index idx_guard_policies_project_id_key on guard_policies (project_id, key) where is_enabled;

alter table guard_policies add constraint fk_guard_policies_org_project
  foreign key (org_id, project_id) references projects (org_id, id) on delete cascade;

alter table guard_policies enable row level security;
create policy tenant_isolation on guard_policies
  using (org_id = hyperion_org_id()) with check (org_id = hyperion_org_id());

create trigger touch_updated_at before update on guard_policies
  for each row execute function hyperion_touch_updated_at();

grant select, insert, update, delete on guard_policies to hyperion_app;

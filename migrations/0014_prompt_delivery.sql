-- Hyperion schema, version 14. Forward-only: never edit this file once merged; add a new migration.
--
-- Prompts delivered to the app.
--
-- 1. `prompt_label_events` is the history of one label: every move appends a row with the version
--    it now points at, the version it pointed at before, and who moved it. A deletion would append
--    `version` NULL, so the column is nullable. The actor's name is a snapshot, because the person
--    or key may be renamed or deleted and the history must still read.
-- 2. `spans` gains the prompt a call used, from the `hyperion.prompt.key` and
--    `hyperion.prompt.version` attributes. Both are nullable: most spans have no prompt.
-- 3. The partial index serves the trace filter "spans that used this prompt": a span with no
--    prompt is never a hit, so it stays out of the index.
--
-- The new table is tenant-owned like its neighbours: row-level security by `org_id`, the app
-- role's grants and the shared `updated_at` trigger.

create table prompt_label_events (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  prompt_id uuid not null,
  label text not null,
  -- The version the label began pointing at; NULL when the label was deleted.
  version integer,
  -- NULL when the label had not pointed anywhere before this row.
  previous_version integer,
  actor_kind text not null check (actor_kind in ('user', 'api_key')),
  actor_id uuid not null,
  -- Snapshot: the user or key may be renamed or deleted after this row.
  actor_name text not null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  -- Like its neighbours, the parent is named by (org_id, id), so an event can never point at
  -- another tenant's prompt even though RLS hides that prompt from the check.
  constraint fk_prompt_label_events_org_prompt
    foreign key (org_id, prompt_id) references prompts (org_id, id) on delete cascade
);
create index idx_prompt_label_events_prompt_id_label_created_at
  on prompt_label_events (prompt_id, label, created_at desc, id desc);

-- The app role gets the same grants as on the tables 0001 created; `grant ... on all tables` ran
-- before this one existed.
grant select, insert, update, delete on prompt_label_events to hyperion_app;

alter table prompt_label_events enable row level security;
create policy tenant_isolation on prompt_label_events
  using (org_id = hyperion_org_id()) with check (org_id = hyperion_org_id());
create trigger touch_updated_at before update on prompt_label_events
  for each row execute function hyperion_touch_updated_at();

alter table spans add column prompt_key text;
alter table spans add column prompt_version integer;
comment on column spans.prompt_key is
  'The prompt a call used, from the hyperion.prompt.key attribute; NULL when it sent none.';
comment on column spans.prompt_version is
  'The prompt version a call used, from the hyperion.prompt.version attribute.';

create index idx_spans_project_id_prompt_key_prompt_version_trace_id
  on spans (project_id, prompt_key, prompt_version, trace_id)
  where prompt_key is not null;

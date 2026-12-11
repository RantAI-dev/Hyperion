-- M9-e: alert channels: Slack incoming webhooks and PagerDuty Events API v2 routing keys.
--
-- 1. A channel belongs to one project. Its destination is a secret, encrypted at rest like a
--    webhook's signing secret; `hint` is the only thing a read path ever shows.
-- 2. `region` picks the PagerDuty Events API host (`us` or `eu`) and is meaningless for Slack, so
--    the table refuses a Slack row that carries one and a PagerDuty row that does not.
-- 3. The last delivery attempt is stored on the row, so the UI can show a channel that stopped
--    working without reading the job queue. `last_error` is fixed text chosen by the worker, never
--    the provider's response body.

create table alert_channels (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  project_id uuid not null,
  kind text not null check (kind in ('slack', 'pagerduty')),
  name text not null,
  -- AES-256-GCM nonce || ciphertext: the Slack incoming-webhook URL, or the PagerDuty routing key.
  target_ciphertext bytea not null,
  -- Host and last four characters of a Slack URL, or the last four of a routing key.
  hint text not null,
  region text,
  event_types text[] not null,
  is_enabled boolean not null default true,
  last_delivery_at timestamptz,
  last_delivery_status text check (last_delivery_status in ('succeeded', 'failed')),
  last_error text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now(),
  constraint fk_alert_channels_org_project
    foreign key (org_id, project_id) references projects (org_id, id) on delete cascade,
  constraint uq_alert_channels_org_id_id unique (org_id, id),
  constraint alert_channels_region_check
    check ((kind = 'slack' and region is null) or (kind = 'pagerduty' and region in ('us', 'eu')))
);

comment on table alert_channels is
  'A project''s Slack incoming webhook or PagerDuty routing key, the events it receives, and its last delivery.';
comment on column alert_channels.target_ciphertext is
  'The destination, encrypted at rest; no read path returns it.';
comment on column alert_channels.hint is
  'What the API shows instead of the destination: host and last four characters, or just the last four.';
comment on column alert_channels.last_delivery_status is
  'How the most recent delivery attempt ended; null before the first attempt.';
comment on column alert_channels.last_error is
  'Fixed text describing the most recent failure, never the provider''s response body.';

create index idx_alert_channels_org_id_project_id_created_at
  on alert_channels (org_id, project_id, created_at desc);

-- Fan-out reads the enabled channels of one project for one event; the list's index covers the
-- project, this partial one covers only the rows a delivery can reach.
create index idx_alert_channels_org_id_project_id_enabled
  on alert_channels (org_id, project_id) where is_enabled;

alter table alert_channels enable row level security;
create policy tenant_isolation on alert_channels
  using (org_id = hyperion_org_id()) with check (org_id = hyperion_org_id());
create trigger touch_updated_at before update on alert_channels
  for each row execute function hyperion_touch_updated_at();
grant select, insert, update, delete on alert_channels to hyperion_app;

-- M9-d: SCIM 2.0 user and group provisioning.
--
-- 1. `memberships.is_suspended` is how a SCIM deprovision keeps the row: `active: false` and
--    `DELETE` suspend the membership so reactivation restores it, and every request checks it.
--    Owners are never suspended; the SCIM handler refuses that before writing.
-- 2. `scim_tokens` is a per-org bearer token, stored as a SHA-256 hash like an API key. Several may
--    be active at once so a rotation never has a gap. The token identifies the org.
-- 3. `scim_users` is the per-org SCIM id, userName, display name and external id for a Hyperion
--    user. The user itself is matched by email, so an IdP never creates a second account for the
--    same person, and a SCIM write never changes the global account.
-- 4. `scim_groups` is a SCIM group with the Hyperion role it grants (admin, member or viewer; NULL
--    for a group that maps to no role). `scim_group_members` is its membership. While a person is
--    in a mapped group, the highest mapped group role decides; with none, their current role stays.
--
-- Every table is tenant-owned: row-level security by `org_id`, grants to the app role and the
-- updated_at trigger. Only the token lookup runs before the tenant is known, so it is one
-- `security definer` function returning the minimum the request needs.

alter table memberships add column is_suspended boolean not null default false;

comment on column memberships.is_suspended is
  'SCIM deprovisioning keeps the row so reactivation restores it; a suspended membership grants nothing.';

create index idx_memberships_org_id_is_suspended
  on memberships (org_id)
  where is_suspended;

create table scim_tokens (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  name text not null,
  -- First characters, shown in lists: "hyp_scim_ab12…".
  prefix text not null,
  token_hash text not null,
  created_by uuid references users (id) on delete set null,
  last_used_at timestamptz,
  revoked_at timestamptz,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_scim_tokens_token_hash on scim_tokens (token_hash);
create index idx_scim_tokens_org_id on scim_tokens (org_id);

create table scim_users (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  user_id uuid not null references users (id) on delete cascade,
  -- The attributes the IdP sent, kept per org. The global `users` row is never written after it is
  -- created, so one org's IdP cannot rename or re-address an account that belongs to another.
  user_name text not null,
  display_name text not null,
  external_id text,
  given_name text,
  family_name text,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_scim_users_org_id_user_id on scim_users (org_id, user_id);
create unique index uq_scim_users_org_id_external_id
  on scim_users (org_id, external_id)
  where external_id is not null;
create unique index uq_scim_users_org_id_user_name on scim_users (org_id, lower(user_name));

create table scim_groups (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  external_id text,
  display_name text not null,
  -- NULL maps to no role: the user falls back to the SSO default, otherwise `member`.
  role text check (role is null or role in ('admin', 'member', 'viewer')),
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create index idx_scim_groups_org_id_display_name
  on scim_groups (org_id, lower(display_name));
create unique index uq_scim_groups_org_id_external_id
  on scim_groups (org_id, external_id)
  where external_id is not null;
alter table scim_groups add constraint uq_scim_groups_org_id_id unique (org_id, id);

create table scim_group_members (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  group_id uuid not null,
  user_id uuid not null references users (id) on delete cascade,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_scim_group_members_group_id_user_id
  on scim_group_members (group_id, user_id);
create index idx_scim_group_members_user_id on scim_group_members (user_id);
alter table scim_group_members add constraint fk_scim_group_members_org_group
  foreign key (org_id, group_id) references scim_groups (org_id, id) on delete cascade;

do $$
declare t text;
begin
  foreach t in array array['scim_tokens', 'scim_users', 'scim_groups', 'scim_group_members'] loop
    execute format('alter table %I enable row level security', t);
    execute format(
      'create policy tenant_isolation on %I using (org_id = hyperion_org_id()) with check (org_id = hyperion_org_id())',
      t
    );
    execute format(
      'create trigger touch_updated_at before update on %I for each row execute function hyperion_touch_updated_at()',
      t
    );
  end loop;
end
$$;

grant select, insert, update, delete
  on scim_tokens, scim_users, scim_groups, scim_group_members
  to hyperion_app;

-- The token lookup runs before the tenant is known. A revoked token is never returned.
create or replace function hyperion_lookup_scim_token(p_token_hash text)
returns table (id uuid, org_id uuid)
language sql stable security definer set search_path = public as $$
  select t.id, t.org_id
  from scim_tokens t
  where t.token_hash = p_token_hash and t.revoked_at is null
$$;

revoke all on function hyperion_lookup_scim_token(text) from public;
grant execute on function hyperion_lookup_scim_token(text) to hyperion_app;

-- Touch last_used_at without opening an owner transaction in the handler.
create or replace function hyperion_touch_scim_token(p_id uuid)
returns void
language sql security definer set search_path = public as $$
  update scim_tokens set last_used_at = now() where id = p_id
$$;

revoke all on function hyperion_touch_scim_token(uuid) from public;
grant execute on function hyperion_touch_scim_token(uuid) to hyperion_app;

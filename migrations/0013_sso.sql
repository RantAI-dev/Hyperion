-- Hyperion schema, version 12. Forward-only: never edit this file once merged; add a new migration.
--
-- OpenID Connect sign-in, one connection per organisation.
--
-- 1. `sso_connections` holds the issuer, client id and encrypted client secret. The secret is
--    sealed with `HYPERION_ENCRYPTION_KEY` like a project secret and never leaves the server.
-- 2. `sso_identities` links an IdP subject to a user. A subject is unique only inside its issuer,
--    and the connection is the pair (issuer, client id), so the key is (connection_id, subject).
-- 3. `sso_login_attempts` is one authorization-code flow in flight: the SHA-256 of the `state`
--    (the state itself is never stored), the PKCE verifier, the nonce and the return path. Ten
--    minutes, single use.
--
-- Every table is tenant-owned, like the rest of the schema: row-level security by `org_id` and
-- the app role's grants. Only the callback's state lookup may run before the tenant is known, so
-- it is one `security definer` function returning the minimum the callback needs.

create table sso_connections (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  issuer text not null,
  client_id text not null,
  -- AES-256-GCM with HYPERION_ENCRYPTION_KEY: nonce || ciphertext.
  client_secret_ciphertext bytea not null,
  default_role text not null default 'member' check (default_role in ('member', 'viewer')),
  -- Members of this org must sign in through the IdP; owners keep password login.
  is_required boolean not null default false,
  is_enabled boolean not null default false,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_sso_connections_org_id on sso_connections (org_id);
alter table sso_connections add constraint uq_sso_connections_org_id_id unique (org_id, id);

create table sso_identities (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  connection_id uuid not null,
  subject text not null,
  user_id uuid not null references users (id) on delete cascade,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_sso_identities_connection_id_subject
  on sso_identities (connection_id, subject);
create index idx_sso_identities_user_id on sso_identities (user_id);
alter table sso_identities add constraint fk_sso_identities_org_connection
  foreign key (org_id, connection_id) references sso_connections (org_id, id) on delete cascade;

create table sso_login_attempts (
  id uuid primary key,
  org_id uuid not null references orgs (id) on delete cascade,
  connection_id uuid not null,
  state_hash text not null,
  code_verifier text not null,
  nonce text not null,
  -- A same-origin path only; the callback never redirects to another origin.
  return_to text not null default '/',
  expires_at timestamptz not null,
  created_at timestamptz not null default now(),
  updated_at timestamptz not null default now()
);
create unique index uq_sso_login_attempts_state_hash on sso_login_attempts (state_hash);
create index idx_sso_login_attempts_expires_at on sso_login_attempts (expires_at);
alter table sso_login_attempts add constraint fk_sso_login_attempts_org_connection
  foreign key (org_id, connection_id) references sso_connections (org_id, id) on delete cascade;

do $$
declare t text;
begin
  foreach t in array array['sso_connections', 'sso_identities', 'sso_login_attempts'] loop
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
  on sso_connections, sso_identities, sso_login_attempts
  to hyperion_app;

-- The state lookup runs before the tenant is known; it returns one attempt by the hash the
-- callback carries, and the callback deletes that row inside the tenant transaction.
create or replace function hyperion_lookup_sso_attempt(p_state_hash text)
returns table (
  id uuid,
  org_id uuid,
  connection_id uuid,
  state_hash text,
  code_verifier text,
  nonce text,
  return_to text,
  expires_at timestamptz,
  created_at timestamptz,
  updated_at timestamptz
)
language sql stable security definer set search_path = public as $$
  select a.id, a.org_id, a.connection_id, a.state_hash, a.code_verifier, a.nonce, a.return_to,
         a.expires_at, a.created_at, a.updated_at
  from sso_login_attempts a
  where a.state_hash = p_state_hash
$$;

revoke all on function hyperion_lookup_sso_attempt(text) from public;
grant execute on function hyperion_lookup_sso_attempt(text) to hyperion_app;

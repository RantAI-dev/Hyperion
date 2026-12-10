-- Hyperion schema, version 3. Forward-only: never edit this file once merged; add a new migration.
--
-- Embed keys may be restricted to the sites that may use them. Each entry is `scheme://host[:port]`
-- with no path; an empty list allows any site (the default, so existing keys keep working).

alter table embed_keys add column allowed_origins text[] not null default '{}';

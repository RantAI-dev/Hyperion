-- Hyperion schema, version 4. Forward-only: never edit this file once merged; add a new migration.
--
-- A provisioned org belongs to the host that created it. `provisioned_by_org_id` is the host's own
-- org; NULL means an instance-admin session provisioned it. `external_id` is unique per host, not
-- per instance, so two hosts may use the same customer id without seeing each other's org.

alter table orgs add column provisioned_by_org_id uuid references orgs (id) on delete set null;

drop index uq_orgs_external_id;

-- Coalesce, not a plain column list: a unique index treats NULLs as distinct and would let one
-- instance-admin scope hold the same external id twice.
create unique index uq_orgs_provisioner_external_id on orgs (
  coalesce(provisioned_by_org_id, '00000000-0000-0000-0000-000000000000'::uuid),
  external_id
) where external_id is not null;

create index idx_orgs_provisioned_by_org_id on orgs (provisioned_by_org_id);

-- Hyperion schema, version 5. Forward-only: never edit this file once merged; add a new migration.
--
-- Claiming an annotation item is a lease: the call that took it holds it until `claim_expires_at`,
-- then another reviewer may take it. Without the column a crashed reviewer would strand an item in
-- `in_progress` forever.

alter table annotation_items add column claim_expires_at timestamptz;

create index idx_annotation_items_status_claim_expires_at
  on annotation_items (status, claim_expires_at)
  where status = 'in_progress';

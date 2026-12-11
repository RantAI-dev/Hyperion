-- M9-c fix: show an admin which stored key pair a destination uses without decrypting it.
--
-- The access key id's last four characters are written when the credentials are saved, the way
-- `alert_channels.hint` does. A read path never decrypts the ciphertext to build a hint.

alter table trace_export_destinations
  add column credential_hint text not null default '';

comment on column trace_export_destinations.credential_hint is
  'The access key id''s last four characters as "…WXYZ", written at save time; never the full key.';

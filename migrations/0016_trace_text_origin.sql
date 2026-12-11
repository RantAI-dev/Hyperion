-- Trace text can be explicit (a root span's input/output or hyperion.input/output) or derived from
-- a child model call. A trace arrives in several exports, so remember when a derived value was
-- seen: among derived candidates the earliest-starting span wins for input and the latest-ending
-- span wins for output, whatever order the batches arrive in. Null means the stored text is
-- explicit, or the column is empty; a timestamp means the text was derived from a span that
-- started (input) or ended (output) at that time.
alter table traces add column input_derived_at timestamptz;
alter table traces add column output_derived_at timestamptz;

comment on column traces.input_derived_at is
  'When input was derived, the candidate span''s start; null for explicit text or an empty column.';
comment on column traces.output_derived_at is
  'When output was derived, the candidate span''s end; null for explicit text or an empty column.';

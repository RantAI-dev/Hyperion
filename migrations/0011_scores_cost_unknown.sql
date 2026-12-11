-- A judge whose model has no price row costs an unknown amount, not zero. The score keeps the
-- judge's cost when it is priced, NULL when it is not, and 0 for a rule or a human verdict.
alter table scores alter column cost_micro_usd drop not null;
alter table scores alter column cost_micro_usd drop default;

comment on column scores.cost_micro_usd is
  'What the judge call that produced the score cost; NULL when the model has no price row, 0 for a rule or a human.';

-- A model that has no price row costs an unknown amount, not zero. The cost columns become
-- nullable and each row that sums them says whether the sum is a lower bound.
alter table traces alter column cost_micro_usd drop not null;
alter table traces add column is_cost_partial boolean not null default false;
alter table spans alter column cost_micro_usd drop not null;
alter table trials alter column cost_micro_usd drop not null;
alter table trials alter column judge_cost_micro_usd drop not null;
alter table runs alter column cost_micro_usd drop not null;
alter table runs add column is_cost_partial boolean not null default false;

-- A run starts with no cost, not a zero: the worker adds only the trials it could price.
alter table runs alter column cost_micro_usd drop default;
alter table trials alter column cost_micro_usd drop default;
alter table trials alter column judge_cost_micro_usd drop default;
alter table traces alter column cost_micro_usd drop default;
alter table spans alter column cost_micro_usd drop default;

comment on column traces.cost_micro_usd is
  'Sum of the priced spans; NULL when no span could be priced. is_cost_partial marks a lower bound.';
comment on column spans.cost_micro_usd is
  'NULL when the model has no price row; the span still carries tokens.';
comment on column trials.cost_micro_usd is
  'Target cost of the trial; NULL when the target model has no price row.';
comment on column runs.cost_micro_usd is
  'Running total of priced trials; is_cost_partial marks a lower bound.';

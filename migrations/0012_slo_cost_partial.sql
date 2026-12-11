-- A cost SLO is the mean over priced traces only. An unpriced trace in the window makes that mean
-- a lower bound, so the SLO and each alert it opens record that beside the value instead of
-- presenting the mean as exact.
alter table slos add column is_value_partial boolean not null default false;
alter table alerts add column is_value_partial boolean not null default false;

comment on column slos.is_value_partial is
  'True when last_value is a lower bound, because the window held a trace whose cost is unknown.';
comment on column alerts.is_value_partial is
  'True when value is a lower bound, because the window held a trace whose cost is unknown.';

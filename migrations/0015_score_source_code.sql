-- Code scorers (M8-c): scores written by user code — an `http` or `script` assertion, or a production
-- score posted through POST /v1/projects/{id}/scores — carry source 'code', like rules and judges
-- already do for theirs.
alter table scores drop constraint scores_source_check;
alter table scores
  add constraint scores_source_check check (source in ('rule', 'judge', 'human', 'feedback', 'code'));

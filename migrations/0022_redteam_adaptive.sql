-- M9-a2: adaptive red teaming and machine-translated attacks.
--
-- A red-team finding from a translated attack, or from an adaptive attack in a
-- machine-translated language (th, vi, tl), is marked here because nobody on the team can
-- check hand-written seeds in those languages: the attacker model wrote the attack text at run
-- time. Every earlier finding stays false.

alter table redteam_findings
  add column is_machine_translated boolean not null default false;

comment on column redteam_findings.is_machine_translated is
  'True when the attack text was machine-translated at run time: a translated case, or an adaptive attack in th, vi or tl.';

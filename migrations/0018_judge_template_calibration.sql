-- Ready-made judge templates: calibration items copied from a template carry where they came
-- from, so agreement can be reported per template. Hand-made items keep all four null.
alter table judge_calibration_items
  add column template_key text,
  add column template_version integer,
  add column language text,
  add column ordinal integer,
  add column tool_calls jsonb not null default '[]',
  add constraint chk_judge_calibration_items_template check (
    (template_key is null and template_version is null and language is null and ordinal is null)
    or
    (template_key is not null and template_version is not null and language is not null and ordinal is not null)
  ),
  add constraint chk_judge_calibration_items_template_values check (
    template_version is null or template_version >= 1
  ),
  add constraint chk_judge_calibration_items_template_ordinal check (
    ordinal is null or ordinal >= 0
  ),
  add constraint chk_judge_calibration_items_template_language check (
    language is null or language in ('en', 'id')
  );

-- Installing the same template twice inserts nothing the second time.
create unique index uq_judge_calibration_items_template
  on judge_calibration_items (judge_id, template_key, template_version, language, ordinal)
  where template_key is not null;

-- The assertion a score came from, with the resolved template version when it came from one.
alter table scores add column assertion jsonb;

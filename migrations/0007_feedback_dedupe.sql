-- Hyperion schema, version 7. Forward-only: never edit this file once merged; add a new migration.
--
-- Feedback from a signed-in host user is one row per (project, trace, external user): a repeated
-- thumbs-down updates that row instead of flooding the table and the annotation queue. Keep the
-- latest row of each key before the unique index can exist.
delete from feedback f
using feedback g
where f.project_id = g.project_id
  and f.trace_id = g.trace_id
  and f.external_user_id is not null
  and f.external_user_id = g.external_user_id
  and (f.created_at, f.id) < (g.created_at, g.id);

create unique index uq_feedback_project_id_trace_id_external_user_id
  on feedback (project_id, trace_id, external_user_id)
  where external_user_id is not null;

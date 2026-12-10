//! Annotation queues and the review items in them. Claiming an item is a 15-minute lease taken
//! with `FOR UPDATE SKIP LOCKED`, so two reviewers never receive the same oldest item.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::library::{
    AnnotationItem, AnnotationItemDetail, AnnotationLabel, AnnotationQueue,
};
use crate::page::{Cursor, Page, PageRequest, build};

/// How long a reviewer holds an item before another may take it.
pub const CLAIM_MINUTES: i32 = 15;

/// The queue a production signal creates on demand, and the name it gets.
pub const DEFAULT_QUEUE_NAME: &str = "Production review";

/// What that queue is for, in one sentence.
pub const DEFAULT_QUEUE_DESCRIPTION: &str =
    "Answers users marked as unhelpful, and samples flagged by online evaluators.";

/// The review questions a queue starts with: the same three the web app offers, so a queue made
/// by a thumbs-down asks a reviewer the same thing as one made by hand.
#[must_use]
pub fn default_rubric() -> Value {
    serde_json::json!([
        {"key": "correct", "label": "The answer is correct", "kind": "binary"},
        {"key": "helpful", "label": "How helpful is it", "kind": "scale"},
        {
            "key": "failure",
            "label": "What went wrong",
            "kind": "categorical",
            "options": ["Wrong facts", "Ignored policy", "Wrong tool", "Tone", "Language", "Other"]
        }
    ])
}

/// What a new queue needs.
pub struct NewQueue<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub name: &'a str,
    pub description: &'a str,
    pub rubric: &'a Value,
}

/// Creates a queue.
///
/// # Errors
/// A driver error.
pub async fn create_queue(
    conn: &mut PgConnection,
    new: &NewQueue<'_>,
) -> Result<AnnotationQueue, DbError> {
    let queue = sqlx::query_as::<_, AnnotationQueue>(
        "insert into annotation_queues (id, org_id, project_id, name, description, rubric)
         values ($1, $2, $3, $4, $5, $6) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.name)
    .bind(new.description)
    .bind(new.rubric)
    .fetch_one(&mut *conn)
    .await?;
    Ok(queue)
}

/// Finds one queue of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get_queue(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<AnnotationQueue>, DbError> {
    let queue = sqlx::query_as::<_, AnnotationQueue>(
        "select * from annotation_queues where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(queue)
}

/// One page of a project's queues, newest first.
///
/// # Errors
/// A driver error.
pub async fn list_queues(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<AnnotationQueue>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, AnnotationQueue>(
        "select * from annotation_queues
         where org_id = $1 and project_id = $2
           and ($3::timestamptz is null or (created_at, id) < ($3, $4::uuid))
         order by created_at desc, id desc
         limit $5",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |queue| Cursor {
        created_at: queue.created_at,
        id: queue.id,
    }))
}

/// How many items are still waiting for a reviewer.
///
/// # Errors
/// A driver error.
pub async fn pending_count(
    conn: &mut PgConnection,
    org_id: Uuid,
    queue_id: Uuid,
) -> Result<i64, DbError> {
    let count = sqlx::query_scalar::<_, i64>(
        "select count(*) from annotation_items
         where org_id = $1 and queue_id = $2 and status = 'pending'",
    )
    .bind(org_id)
    .bind(queue_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(count)
}

/// Adds an item to a queue. The traces slice and the worker use this; the API only reads them.
///
/// # Errors
/// `DbError::Conflict` when neither a trace nor a trial is named.
pub async fn create_item(
    conn: &mut PgConnection,
    org_id: Uuid,
    queue_id: Uuid,
    trace_id: Option<&str>,
    trial_id: Option<Uuid>,
    origin: &Value,
) -> Result<AnnotationItem, DbError> {
    let item = sqlx::query_as::<_, AnnotationItem>(
        "insert into annotation_items (id, org_id, queue_id, trace_id, trial_id, origin)
         values ($1, $2, $3, $4, $5, $6) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(queue_id)
    .bind(trace_id)
    .bind(trial_id)
    .bind(origin)
    .fetch_one(&mut *conn)
    .await?;
    Ok(item)
}

/// Finds one item of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get_item(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<AnnotationItem>, DbError> {
    let item = sqlx::query_as::<_, AnnotationItem>(
        "select * from annotation_items where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(item)
}

/// The oldest claimable item, claimed for `user` until the lease expires; `None` when empty.
///
/// # Errors
/// A driver error.
pub async fn claim_next(
    conn: &mut PgConnection,
    org_id: Uuid,
    queue_id: Uuid,
    user: Uuid,
) -> Result<Option<AnnotationItemDetail>, DbError> {
    let claimed = sqlx::query_scalar::<_, Uuid>(
        "update annotation_items
         set status = 'in_progress', assigned_to = $3,
             claim_expires_at = now() + make_interval(mins => $4)
         where id = (
           select id from annotation_items
           where org_id = $1 and queue_id = $2
             and (status = 'pending'
                  or (status = 'in_progress' and claim_expires_at < now()))
           order by created_at, id
           limit 1
           for update skip locked
         )
         returning id",
    )
    .bind(org_id)
    .bind(queue_id)
    .bind(user)
    .bind(CLAIM_MINUTES)
    .fetch_optional(&mut *conn)
    .await?;
    match claimed {
        Some(id) => detail(conn, org_id, queue_id, id).await,
        None => Ok(None),
    }
}

/// One item with the trace or trial it points at.
///
/// # Errors
/// A driver error.
pub async fn detail(
    conn: &mut PgConnection,
    org_id: Uuid,
    queue_id: Uuid,
    id: Uuid,
) -> Result<Option<AnnotationItemDetail>, DbError> {
    // A trace id is unique inside a project, not inside an org: the join carries the queue's
    // `project_id` so an item never shows a trace from another project of the same tenant.
    let detail = sqlx::query_as::<_, AnnotationItemDetail>(
        "select i.id, i.org_id, i.queue_id, i.trace_id, i.trial_id, i.status, i.assigned_to,
                i.origin, i.claim_expires_at, i.created_at, i.updated_at,
                t.input as input,
                coalesce(t.output, tr.output ->> 'text') as output,
                null::text as expected
         from annotation_items i
         join annotation_queues q
           on q.org_id = i.org_id and q.id = i.queue_id
         left join traces t
           on t.org_id = i.org_id and t.project_id = q.project_id and t.trace_id = i.trace_id
         left join trials tr
           on tr.org_id = i.org_id and tr.id = i.trial_id
         where i.org_id = $1 and i.queue_id = $2 and i.id = $3",
    )
    .bind(org_id)
    .bind(queue_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(detail)
}

/// Records the claimer's label and closes the item, but only while `user` still holds a live
/// claim. Both the check and the close are one statement, so a claim that expires between the
/// handler's look-up and this write cannot be labelled by its old holder.
///
/// Returns `None` when the caller no longer holds the claim; the caller answers
/// `409 annotation_claimed` and nothing is written.
///
/// # Errors
/// A driver error.
pub async fn label_claimed(
    conn: &mut PgConnection,
    org_id: Uuid,
    queue_id: Uuid,
    item_id: Uuid,
    user: Uuid,
    values: &Value,
    comment: Option<&str>,
) -> Result<Option<AnnotationLabel>, DbError> {
    let closed = sqlx::query_scalar::<_, Uuid>(
        "update annotation_items
         set status = 'done', claim_expires_at = null
         where org_id = $1 and queue_id = $2 and id = $3
           and assigned_to = $4 and status = 'in_progress' and claim_expires_at > now()
         returning id",
    )
    .bind(org_id)
    .bind(queue_id)
    .bind(item_id)
    .bind(user)
    .fetch_optional(&mut *conn)
    .await?;
    if closed.is_none() {
        return Ok(None);
    }
    let label = sqlx::query_as::<_, AnnotationLabel>(
        "insert into annotation_labels (id, org_id, item_id, user_id, values, comment)
         values ($1, $2, $3, $4, $5, $6)
         on conflict (item_id, user_id) do update
           set values = excluded.values, comment = excluded.comment
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(item_id)
    .bind(user)
    .bind(values)
    .bind(comment)
    .fetch_one(&mut *conn)
    .await?;
    Ok(Some(label))
}

/// Closes an item the caller holds without a label; false when it was gone.
///
/// # Errors
/// A driver error.
pub async fn skip_claimed(
    conn: &mut PgConnection,
    org_id: Uuid,
    item_id: Uuid,
    user: Uuid,
) -> Result<bool, DbError> {
    let result = sqlx::query(
        "update annotation_items
         set status = 'skipped', claim_expires_at = null
         where org_id = $1 and id = $2 and assigned_to = $3 and status = 'in_progress'",
    )
    .bind(org_id)
    .bind(item_id)
    .bind(user)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// The project's default queue, created on demand. A queue named `Production review` wins when it
/// exists, as does a legacy queue named `Default`; otherwise the oldest queue is the default, so a
/// project that renamed its only queue still gets its feedback items somewhere a person will look.
///
/// # Errors
/// A driver error.
pub async fn default_queue(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
) -> Result<Uuid, DbError> {
    let existing = sqlx::query_scalar::<_, Uuid>(
        "select id from annotation_queues
         where org_id = $1 and project_id = $2
         order by (name in ('Production review', 'Default')) desc, created_at, id
         limit 1",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_optional(&mut *conn)
    .await?;
    if let Some(id) = existing {
        return Ok(id);
    }
    let rubric = default_rubric();
    let id = sqlx::query_scalar::<_, Uuid>(
        "insert into annotation_queues (id, org_id, project_id, name, description, rubric)
         values ($1, $2, $3, $4, $5, $6)
         returning id",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(project_id)
    .bind(DEFAULT_QUEUE_NAME)
    .bind(DEFAULT_QUEUE_DESCRIPTION)
    .bind(&rubric)
    .fetch_one(&mut *conn)
    .await?;
    Ok(id)
}

/// True when this trace already has an open item in the queue, so a repeated thumbs-down does not
/// add a second one.
///
/// # Errors
/// A driver error.
pub async fn has_open_for_trace(
    conn: &mut PgConnection,
    org_id: Uuid,
    queue_id: Uuid,
    trace_id: &str,
) -> Result<bool, DbError> {
    let open = sqlx::query_scalar::<_, bool>(
        "select exists (
           select 1 from annotation_items
           where org_id = $1 and queue_id = $2 and trace_id = $3
             and status in ('pending', 'in_progress')
         )",
    )
    .bind(org_id)
    .bind(queue_id)
    .bind(trace_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(open)
}

//! Suites: the stored form of a `SuiteSpec`, its cases, inheritance and which suites a target
//! runs.
use std::collections::BTreeMap;

use hyperion_core::suite::SUITE_FORMAT_VERSION;
use hyperion_core::{CasePolicy, SuiteDefaults, SuiteSpec, TriggerKind};
use serde_json::Value;
use sha2::{Digest, Sha256};
use sqlx::PgConnection;
use sqlx::types::Json;
use uuid::Uuid;

use crate::Db;
use crate::error::DbError;
use crate::models::suite::{CaseRecord, Suite};
use crate::page::{Cursor, Page, PageRequest, build};

/// Longest `parent_suite_id` chain a suite may have.
const MAX_DEPTH: usize = 8;

/// What a new suite needs.
pub struct NewSuite<'a> {
    /// `None` for a platform suite.
    pub org_id: Option<Uuid>,
    pub project_id: Option<Uuid>,
    pub target_id: Option<Uuid>,
    pub parent_suite_id: Option<Uuid>,
    pub level: &'a str,
    pub key: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub defaults: &'a SuiteDefaults,
    pub triggers: &'a [String],
    pub gate: &'a Value,
    pub is_auto_attached: bool,
    pub source: &'a str,
}

/// What a new platform suite needs. It has no org, project or target field on purpose: the owner
/// connection bypasses RLS, so a tenant id here would write a row in another org's name.
pub struct NewPlatformSuite<'a> {
    pub parent_suite_id: Option<Uuid>,
    pub key: &'a str,
    pub name: &'a str,
    pub description: &'a str,
    pub defaults: &'a SuiteDefaults,
    pub triggers: &'a [String],
    pub gate: &'a Value,
    pub is_auto_attached: bool,
    pub source: &'a str,
}

impl NewPlatformSuite<'_> {
    fn to_new_suite(&self) -> NewSuite<'_> {
        NewSuite {
            org_id: None,
            project_id: None,
            target_id: None,
            parent_suite_id: self.parent_suite_id,
            level: "platform",
            key: self.key,
            name: self.name,
            description: self.description,
            defaults: self.defaults,
            triggers: self.triggers,
            gate: self.gate,
            is_auto_attached: self.is_auto_attached,
            source: self.source,
        }
    }
}

/// Filters a suite list accepts.
#[derive(Debug, Clone, Copy, Default)]
pub struct SuiteFilter<'a> {
    pub project_id: Option<Uuid>,
    pub target_id: Option<Uuid>,
    pub level: Option<&'a str>,
    /// Exact key; a project suite and an inherited org or platform suite may share one.
    pub key: Option<&'a str>,
}

/// What an update may change; `None` leaves a field alone.
pub struct SuiteUpdate<'a> {
    pub name: Option<&'a str>,
    pub description: Option<&'a str>,
    pub defaults: Option<&'a SuiteDefaults>,
    pub triggers: Option<&'a [String]>,
    pub gate: Option<&'a Value>,
    pub is_auto_attached: Option<bool>,
}

/// Inserts a suite.
///
/// # Errors
/// `DbError::Conflict` when the key is taken in this scope; `NotFound` when the project or target
/// belongs to another tenant; `DbError::Invalid` when the level and the scope disagree.
pub async fn create(conn: &mut PgConnection, new: &NewSuite<'_>) -> Result<Suite, DbError> {
    check_scope(new)?;
    let suite = sqlx::query_as::<_, Suite>(
        "insert into suites
           (id, org_id, project_id, target_id, parent_suite_id, level, key, name, description,
            defaults, triggers, gate, is_auto_attached, source)
         values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12, $13, $14) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.target_id)
    .bind(new.parent_suite_id)
    .bind(new.level)
    .bind(new.key)
    .bind(new.name)
    .bind(new.description)
    .bind(Json(new.defaults))
    .bind(new.triggers)
    .bind(new.gate)
    .bind(new.is_auto_attached)
    .bind(new.source)
    .fetch_one(&mut *conn)
    .await?;
    Ok(suite)
}

/// The level and the scope must agree. Only a platform suite omits the org, and a platform suite
/// names no tenant: the owner connection would otherwise write a row in someone else's name.
fn check_scope(new: &NewSuite<'_>) -> Result<(), DbError> {
    let names_a_tenant =
        new.org_id.is_some() || new.project_id.is_some() || new.target_id.is_some();
    match (new.level, names_a_tenant) {
        ("platform", false) => Ok(()),
        ("platform", true) => Err(DbError::Invalid("a platform suite names a tenant")),
        (_, true) => Ok(()),
        (_, false) => Err(DbError::Invalid("only a platform suite omits org_id")),
    }
}

/// Finds a suite the tenant may read: its own, or a platform suite.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<Suite>, DbError> {
    let suite = sqlx::query_as::<_, Suite>(
        "select * from suites where id = $2 and (org_id = $1 or org_id is null)",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(suite)
}

/// Finds a tenant suite by key within a project scope (`None` means an org-level suite).
///
/// # Errors
/// A driver error.
pub async fn by_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Option<Uuid>,
    key: &str,
) -> Result<Option<Suite>, DbError> {
    let suite = sqlx::query_as::<_, Suite>(
        "select * from suites
         where org_id = $1 and project_id is not distinct from $2 and key = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(suite)
}

/// How many live cases a suite has, platform cases included.
///
/// # Errors
/// A driver error.
pub async fn case_count(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
) -> Result<i64, DbError> {
    let count = sqlx::query_scalar::<_, i64>(
        "select count(*) from cases
         where suite_id = $2 and (org_id = $1 or org_id is null) and not is_archived",
    )
    .bind(org_id)
    .bind(suite_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(count)
}

/// Points a tenant suite at a parent (or clears it) and bumps its revision.
///
/// # Errors
/// `DbError::NotFound` when the suite is not the tenant's; a foreign key violation when the parent
/// is not visible to this tenant.
pub async fn set_parent(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    parent_suite_id: Option<Uuid>,
) -> Result<Suite, DbError> {
    let suite = sqlx::query_as::<_, Suite>(
        "update suites set parent_suite_id = $3, revision = revision + 1
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(parent_suite_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(suite)
}

/// One page of the suites the tenant may read: its own plus the inherited platform suites, newest
/// first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    filter: &SuiteFilter<'_>,
    request: &PageRequest,
) -> Result<Page<Suite>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Suite>(
        "select * from suites
         where (org_id = $1 or org_id is null)
           and ($2::uuid is null or project_id = $2 or project_id is null)
           and ($3::uuid is null or target_id = $3)
           and ($4::text is null or level = $4)
           and ($5::timestamptz is null or (created_at, id) < ($5, $6::uuid))
           and ($8::text is null or key = $8)
         order by created_at desc, id desc
         limit $7",
    )
    .bind(org_id)
    .bind(filter.project_id)
    .bind(filter.target_id)
    .bind(filter.level)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .bind(filter.key)
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |suite| Cursor {
        created_at: suite.created_at,
        id: suite.id,
    }))
}

/// Updates the editable fields and bumps the revision.
///
/// # Errors
/// `DbError::NotFound` when the suite is not the tenant's (platform suites included).
pub async fn update(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    update: &SuiteUpdate<'_>,
) -> Result<Suite, DbError> {
    let suite = sqlx::query_as::<_, Suite>(
        "update suites set
           name = coalesce($3::text, name),
           description = coalesce($4::text, description),
           defaults = coalesce($5::jsonb, defaults),
           triggers = coalesce($6::text[], triggers),
           gate = coalesce($7::jsonb, gate),
           is_auto_attached = coalesce($8::bool, is_auto_attached),
           revision = revision + 1
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(update.name)
    .bind(update.description)
    .bind(update.defaults.map(Json))
    .bind(update.triggers)
    .bind(update.gate)
    .bind(update.is_auto_attached)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(suite)
}

/// Archives a suite without deleting its history.
///
/// # Errors
/// `DbError::NotFound` when the suite is not the tenant's.
pub async fn archive(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<Suite, DbError> {
    let suite = sqlx::query_as::<_, Suite>(
        "update suites set is_archived = true, revision = revision + 1
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(suite)
}

/// Drops a suite and its cases that were created for a run which never used them. Only an
/// unshared generated suite qualifies: its cases are removed first, and a run that still names it
/// makes the delete fail rather than leave a dangling reference.
///
/// # Errors
/// A driver error.
pub async fn discard(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<(), DbError> {
    sqlx::query("delete from cases where org_id = $1 and suite_id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    sqlx::query("delete from suites where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Creates or updates a suite from a spec and replaces its cases, in the caller's transaction.
///
/// The second value is whether anything changed: an identical `content_hash` short-circuits, so a
/// repeated import is a no-op.
///
/// # Errors
/// `DbError::Conflict` when the key is taken by a suite of another scope.
pub async fn upsert_from_spec(
    conn: &mut PgConnection,
    org_id: Option<Uuid>,
    project_id: Option<Uuid>,
    target_id: Option<Uuid>,
    level: &str,
    spec: &SuiteSpec,
    source: &str,
) -> Result<(Suite, bool), DbError> {
    let content_hash = content_hash(spec);
    let existing = sqlx::query_as::<_, Suite>(
        "select * from suites
         where org_id is not distinct from $1 and project_id is not distinct from $2 and key = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(&spec.key)
    .fetch_optional(&mut *conn)
    .await?;

    let triggers: Vec<String> = spec.triggers.iter().map(trigger_str).collect();

    let suite = match existing {
        Some(suite) if suite.content_hash == content_hash => return Ok((suite, false)),
        Some(suite) => {
            sqlx::query_as::<_, Suite>(
                "update suites set
                   name = $3, description = $4, defaults = $5, triggers = $6,
                   content_hash = $7, source = $8, level = $9,
                   target_id = coalesce($10::uuid, target_id),
                   revision = revision + 1, is_archived = false
                 where org_id is not distinct from $1 and id = $2 returning *",
            )
            .bind(org_id)
            .bind(suite.id)
            .bind(&spec.name)
            .bind(spec.description.clone().unwrap_or_default())
            .bind(Json(&spec.defaults))
            .bind(&triggers)
            .bind(&content_hash)
            .bind(source)
            .bind(level)
            .bind(target_id)
            .fetch_one(&mut *conn)
            .await?
        }
        None => {
            sqlx::query_as::<_, Suite>(
                "insert into suites
                   (id, org_id, project_id, target_id, level, key, name, description, defaults,
                    triggers, source, content_hash)
                 values ($1, $2, $3, $4, $5, $6, $7, $8, $9, $10, $11, $12) returning *",
            )
            .bind(Uuid::now_v7())
            .bind(org_id)
            .bind(project_id)
            .bind(target_id)
            .bind(level)
            .bind(&spec.key)
            .bind(&spec.name)
            .bind(spec.description.clone().unwrap_or_default())
            .bind(Json(&spec.defaults))
            .bind(&triggers)
            .bind(source)
            .bind(&content_hash)
            .fetch_one(&mut *conn)
            .await?
        }
    };

    replace_cases(&mut *conn, org_id, suite.id, spec).await?;
    Ok((suite, true))
}

/// Creates a platform suite through the owner connection.
///
/// # Errors
/// `DbError::Conflict` when the key is taken.
pub async fn create_platform(db: &Db, new: &NewPlatformSuite<'_>) -> Result<Suite, DbError> {
    let mut conn = db.admin_pool().acquire().await?;
    create(&mut conn, &new.to_new_suite()).await
}

/// Creates or updates a platform suite (`org_id NULL`) from a spec through the owner connection.
///
/// # Errors
/// `DbError::Conflict` when the key is taken.
pub async fn upsert_platform_from_spec(
    db: &Db,
    spec: &SuiteSpec,
) -> Result<(Suite, bool), DbError> {
    let mut conn = db.admin_pool().acquire().await?;
    upsert_from_spec(&mut conn, None, None, None, "platform", spec, "code").await
}

/// Rebuilds the spec a suite was imported from. Round-trips with [`upsert_from_spec`].
///
/// # Errors
/// `DbError::NotFound` when the suite is not visible to the tenant.
pub async fn to_spec(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
) -> Result<SuiteSpec, DbError> {
    let suite = get(&mut *conn, org_id, suite_id)
        .await?
        .ok_or(DbError::NotFound)?;
    let cases = sqlx::query_as::<_, CaseRecord>(
        "select * from cases where suite_id = $1 and not is_archived
         order by position, id",
    )
    .bind(suite.id)
    .fetch_all(&mut *conn)
    .await?;

    let extends = match suite.parent_suite_id {
        Some(parent) => sqlx::query_scalar::<_, String>("select key from suites where id = $1")
            .bind(parent)
            .fetch_optional(&mut *conn)
            .await?
            .into_iter()
            .collect(),
        None => Vec::new(),
    };

    let opt_outs = sqlx::query_as::<_, (String, String)>(
        "select c.key, o.reason
         from case_opt_outs o join cases c on c.id = o.case_id
         where o.org_id = $1 and o.suite_id = $2
         order by c.key",
    )
    .bind(org_id)
    .bind(suite.id)
    .fetch_all(&mut *conn)
    .await?
    .into_iter()
    .collect::<BTreeMap<String, String>>();

    Ok(SuiteSpec {
        version: SUITE_FORMAT_VERSION,
        key: suite.key,
        name: suite.name,
        description: if suite.description.is_empty() {
            None
        } else {
            Some(suite.description)
        },
        extends,
        target: None,
        judge: None,
        defaults: suite.defaults.0,
        triggers: suite
            .triggers
            .iter()
            .filter_map(|name| trigger_from_str(name))
            .collect(),
        opt_outs,
        cases: cases.into_iter().map(|case| case.spec.0).collect(),
    })
}

/// The suite's parents, root first. Refuses a chain longer than 8 and a cycle.
///
/// # Errors
/// `DbError::NotFound` when the suite or one of its parents is gone; `DbError::Conflict("suite_cycle")`
/// on a cycle.
pub async fn ancestors(
    conn: &mut PgConnection,
    org_id: Uuid,
    suite_id: Uuid,
) -> Result<Vec<Suite>, DbError> {
    let suite = get(&mut *conn, org_id, suite_id)
        .await?
        .ok_or(DbError::NotFound)?;
    let mut seen = vec![suite.id];
    let mut chain = Vec::new();
    let mut next = suite.parent_suite_id;
    while let Some(parent_id) = next {
        if chain.len() >= MAX_DEPTH {
            return Err(DbError::Conflict("suite_ancestors_too_deep".to_owned()));
        }
        if seen.contains(&parent_id) {
            return Err(DbError::Conflict("suite_cycle".to_owned()));
        }
        let parent = get(&mut *conn, org_id, parent_id)
            .await?
            .ok_or(DbError::NotFound)?;
        seen.push(parent.id);
        next = parent.parent_suite_id;
        chain.push(parent);
    }
    chain.reverse();
    Ok(chain)
}

/// The suites to run for a target: its agent suites plus every auto-attached org or platform suite
/// that is not already inherited through one of them.
///
/// # Errors
/// A driver error.
pub async fn for_target(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    target_id: Uuid,
) -> Result<Vec<Suite>, DbError> {
    let suites = sqlx::query_as::<_, Suite>(
        "with recursive agent as (
           select id from suites
           where org_id = $1 and project_id = $2 and target_id = $3
             and level = 'agent' and not is_archived
         ),
         chain (id, parent_suite_id) as (
           select id, parent_suite_id from suites where id in (select id from agent)
           union
           select p.id, p.parent_suite_id
           from suites p join chain c on p.id = c.parent_suite_id
         )
         select distinct s.* from suites s
         where s.id in (select id from agent)
            or (s.level in ('org', 'platform')
                and s.is_auto_attached and not s.is_archived
                and (s.org_id = $1 or s.org_id is null)
                and s.id not in (select id from chain))
         order by s.created_at, s.id",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(target_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(suites)
}

/// `sha256` hex of the spec's JSON; the same file always yields the same value.
fn content_hash(spec: &SuiteSpec) -> String {
    // A SuiteSpec is plain strings, numbers, booleans and JSON values; serialization cannot fail.
    let mut hasher = Sha256::new();
    hasher.update(serde_json::to_vec(spec).unwrap_or_default());
    hex::encode(hasher.finalize())
}

fn trigger_str(trigger: &TriggerKind) -> String {
    match trigger {
        TriggerKind::Publish => "publish",
        TriggerKind::ModelChange => "model_change",
        TriggerKind::KnowledgeUpdate => "knowledge_update",
        TriggerKind::PromptChange => "prompt_change",
        TriggerKind::Schedule => "schedule",
        TriggerKind::Manual => "manual",
    }
    .to_owned()
}

fn trigger_from_str(name: &str) -> Option<TriggerKind> {
    serde_json::from_value(serde_json::Value::String(name.to_owned())).ok()
}

/// Writes the spec's cases and archives the ones it no longer has, keeping file order.
async fn replace_cases(
    conn: &mut PgConnection,
    org_id: Option<Uuid>,
    suite_id: Uuid,
    spec: &SuiteSpec,
) -> Result<(), DbError> {
    for (position, case) in spec.cases.iter().enumerate() {
        let policy = match case.policy {
            CasePolicy::Default => "default",
            CasePolicy::Required => "required",
        };
        sqlx::query(
            "insert into cases
               (id, org_id, suite_id, key, spec, policy, position, source_trace_id)
             values ($1, $2, $3, $4, $5, $6, $7, $8)
             on conflict (suite_id, key) do update set
               spec = excluded.spec,
               policy = excluded.policy,
               position = excluded.position,
               source_trace_id = coalesce(excluded.source_trace_id, cases.source_trace_id),
               is_archived = false",
        )
        .bind(Uuid::now_v7())
        .bind(org_id)
        .bind(suite_id)
        .bind(&case.key)
        .bind(Json(case))
        .bind(policy)
        .bind(i32::try_from(position).unwrap_or(i32::MAX))
        .bind(case.source_trace_id.as_deref())
        .execute(&mut *conn)
        .await?;
    }
    let keys: Vec<String> = spec.cases.iter().map(|case| case.key.clone()).collect();
    sqlx::query(
        "update cases set is_archived = true
         where suite_id = $1 and org_id is not distinct from $2
           and not (key = any($3)) and not is_archived",
    )
    .bind(suite_id)
    .bind(org_id)
    .bind(&keys)
    .execute(&mut *conn)
    .await?;
    Ok(())
}

//! Datasets and their items. A dataset's `version` moves forward on every item change, so a client
//! can tell whether the snapshot it copied is still current.
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::library::{Dataset, DatasetItem};
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new dataset needs.
pub struct NewDataset<'a> {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub key: &'a str,
    pub name: &'a str,
    pub description: &'a str,
}

/// A dataset and the number of its current items, as one row of the list query.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct DatasetWithCount {
    #[sqlx(flatten)]
    pub dataset: Dataset,
    pub item_count: i64,
}

/// One item to add, already validated by the handler.
pub struct NewDatasetItem<'a> {
    pub input: &'a Value,
    pub expected: Option<&'a str>,
    pub context: &'a Value,
    pub metadata: &'a Value,
    pub source_trace_id: Option<&'a str>,
}

/// Creates a dataset with a key unique within the project.
///
/// # Errors
/// `DbError::Conflict` when the key is taken.
pub async fn create(conn: &mut PgConnection, new: &NewDataset<'_>) -> Result<Dataset, DbError> {
    let dataset = sqlx::query_as::<_, Dataset>(
        "insert into datasets (id, org_id, project_id, key, name, description)
         values ($1, $2, $3, $4, $5, $6) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.project_id)
    .bind(new.key)
    .bind(new.name)
    .bind(new.description)
    .fetch_one(&mut *conn)
    .await?;
    Ok(dataset)
}

/// Finds one dataset of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<Dataset>, DbError> {
    let dataset =
        sqlx::query_as::<_, Dataset>("select * from datasets where org_id = $1 and id = $2")
            .bind(org_id)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(dataset)
}

/// Finds a dataset by its key within the project.
///
/// # Errors
/// A driver error.
pub async fn by_key(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    key: &str,
) -> Result<Option<Dataset>, DbError> {
    let dataset = sqlx::query_as::<_, Dataset>(
        "select * from datasets where org_id = $1 and project_id = $2 and key = $3",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(key)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(dataset)
}

/// One page of a project's datasets, newest first.
///
/// # Errors
/// A driver error.
pub async fn list(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<Dataset>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, Dataset>(
        "select * from datasets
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
    Ok(build(rows, request, |dataset| Cursor {
        created_at: dataset.created_at,
        id: dataset.id,
    }))
}

/// One page of a project's datasets with the count of current items in each, newest first. The
/// count is part of the list query, so a page costs one query rather than one per dataset.
///
/// # Errors
/// A driver error.
pub async fn list_with_counts(
    conn: &mut PgConnection,
    org_id: Uuid,
    project_id: Uuid,
    request: &PageRequest,
) -> Result<Page<DatasetWithCount>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, DatasetWithCount>(
        "select d.*,
                (select count(*) from dataset_items i
                 where i.org_id = d.org_id and i.dataset_id = d.id
                   and i.version_removed is null) as item_count
         from datasets d
         where d.org_id = $1 and d.project_id = $2
           and ($3::timestamptz is null or (d.created_at, d.id) < ($3, $4::uuid))
         order by d.created_at desc, d.id desc
         limit $5",
    )
    .bind(org_id)
    .bind(project_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |row| Cursor {
        created_at: row.dataset.created_at,
        id: row.dataset.id,
    }))
}

/// How many items are in the dataset right now.
///
/// # Errors
/// A driver error.
pub async fn item_count(
    conn: &mut PgConnection,
    org_id: Uuid,
    dataset_id: Uuid,
) -> Result<i64, DbError> {
    let count = sqlx::query_scalar::<_, i64>(
        "select count(*) from dataset_items
         where org_id = $1 and dataset_id = $2 and version_removed is null",
    )
    .bind(org_id)
    .bind(dataset_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(count)
}

/// Moves the dataset to its next version and returns the row.
///
/// # Errors
/// `DbError::NotFound` when the dataset is not this tenant's.
pub async fn bump_version(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Dataset, DbError> {
    let dataset = sqlx::query_as::<_, Dataset>(
        "update datasets set version = version + 1 where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(dataset)
}

/// Adds items at the dataset's current version.
///
/// # Errors
/// A driver error.
pub async fn add_items(
    conn: &mut PgConnection,
    org_id: Uuid,
    dataset_id: Uuid,
    version: i32,
    items: &[NewDatasetItem<'_>],
) -> Result<Vec<DatasetItem>, DbError> {
    let mut added = Vec::with_capacity(items.len());
    for item in items {
        let row = sqlx::query_as::<_, DatasetItem>(
            "insert into dataset_items
               (id, org_id, dataset_id, input, expected, context, metadata,
                source_trace_id, version_added)
             values ($1, $2, $3, $4, $5, $6, $7, $8, $9) returning *",
        )
        .bind(Uuid::now_v7())
        .bind(org_id)
        .bind(dataset_id)
        .bind(item.input)
        .bind(item.expected)
        .bind(item.context)
        .bind(item.metadata)
        .bind(item.source_trace_id)
        .bind(version)
        .fetch_one(&mut *conn)
        .await?;
        added.push(row);
    }
    Ok(added)
}

/// Removes an item from the current version; true when one was there.
///
/// # Errors
/// A driver error.
pub async fn remove_item(
    conn: &mut PgConnection,
    org_id: Uuid,
    dataset_id: Uuid,
    item_id: Uuid,
    version: i32,
) -> Result<bool, DbError> {
    let result = sqlx::query(
        "update dataset_items set version_removed = $4
         where org_id = $1 and dataset_id = $2 and id = $3 and version_removed is null",
    )
    .bind(org_id)
    .bind(dataset_id)
    .bind(item_id)
    .bind(version)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// One page of the dataset's current items, oldest first.
///
/// # Errors
/// A driver error.
pub async fn list_items(
    conn: &mut PgConnection,
    org_id: Uuid,
    dataset_id: Uuid,
    request: &PageRequest,
) -> Result<Page<DatasetItem>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, DatasetItem>(
        "select * from dataset_items
         where org_id = $1 and dataset_id = $2 and version_removed is null
           and ($3::timestamptz is null or (created_at, id) > ($3, $4::uuid))
         order by created_at, id
         limit $5",
    )
    .bind(org_id)
    .bind(dataset_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |item| Cursor {
        created_at: item.created_at,
        id: item.id,
    }))
}

/// Every current item, in insertion order; what export and `to-suite` read.
///
/// # Errors
/// A driver error.
pub async fn all_items(
    conn: &mut PgConnection,
    org_id: Uuid,
    dataset_id: Uuid,
) -> Result<Vec<DatasetItem>, DbError> {
    let rows = sqlx::query_as::<_, DatasetItem>(
        "select * from dataset_items
         where org_id = $1 and dataset_id = $2 and version_removed is null
         order by created_at, id",
    )
    .bind(org_id)
    .bind(dataset_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

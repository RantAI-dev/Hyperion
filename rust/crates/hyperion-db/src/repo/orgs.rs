//! Orgs (the tenant) and who belongs to them.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::identity::{Org, OrgWithRole};

/// Creates an org with a unique slug.
///
/// # Errors
/// `DbError::Conflict` when the slug or external id is taken.
pub async fn create(
    conn: &mut PgConnection,
    slug: &str,
    name: &str,
    external_id: Option<&str>,
) -> Result<Org, DbError> {
    let org = sqlx::query_as::<_, Org>(
        "insert into orgs (id, slug, name, external_id) values ($1, $2, $3, $4) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(slug)
    .bind(name)
    .bind(external_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(org)
}

/// Finds an org by id.
///
/// # Errors
/// A driver error.
pub async fn by_id(conn: &mut PgConnection, id: Uuid) -> Result<Option<Org>, DbError> {
    let org = sqlx::query_as::<_, Org>("select * from orgs where id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(org)
}

/// Finds an org by its URL slug.
///
/// # Errors
/// A driver error.
pub async fn by_slug(conn: &mut PgConnection, slug: &str) -> Result<Option<Org>, DbError> {
    let org = sqlx::query_as::<_, Org>("select * from orgs where slug = $1")
        .bind(slug)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(org)
}

/// Renames an org.
///
/// # Errors
/// `DbError::NotFound` when the org does not exist.
pub async fn rename(conn: &mut PgConnection, id: Uuid, name: &str) -> Result<Org, DbError> {
    let org = sqlx::query_as::<_, Org>("update orgs set name = $2 where id = $1 returning *")
        .bind(id)
        .bind(name)
        .fetch_optional(&mut *conn)
        .await?
        .ok_or(DbError::NotFound)?;
    Ok(org)
}

/// Provisions an org from a host platform: creates it the first time and updates its name and slug
/// afterwards. The second value says whether this call created it.
///
/// # Errors
/// `DbError::Conflict` when the new slug belongs to another org.
pub async fn upsert_by_external_id(
    conn: &mut PgConnection,
    external_id: &str,
    name: &str,
    slug: &str,
) -> Result<(Org, bool), DbError> {
    if let Some(org) = by_external_id(&mut *conn, external_id).await? {
        let org = sqlx::query_as::<_, Org>(
            "update orgs set name = $2, slug = $3 where id = $1 returning *",
        )
        .bind(org.id)
        .bind(name)
        .bind(slug)
        .fetch_one(&mut *conn)
        .await?;
        return Ok((org, false));
    }
    let org = create(&mut *conn, slug, name, Some(external_id)).await?;
    Ok((org, true))
}

async fn by_external_id(
    conn: &mut PgConnection,
    external_id: &str,
) -> Result<Option<Org>, DbError> {
    let org = sqlx::query_as::<_, Org>("select * from orgs where external_id = $1")
        .bind(external_id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(org)
}

/// Finds an org by the id its host platform gave it.
///
/// # Errors
/// A driver error.
pub async fn find_by_external_id(
    conn: &mut PgConnection,
    external_id: &str,
) -> Result<Option<Org>, DbError> {
    by_external_id(conn, external_id).await
}

/// Every org the user belongs to, with their role, newest first.
///
/// # Errors
/// A driver error.
pub async fn list_for_user(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<Vec<OrgWithRole>, DbError> {
    let orgs = sqlx::query_as::<_, OrgWithRole>(
        "select o.id, o.slug, o.name, o.external_id, o.settings, m.role,
                o.created_at, o.updated_at
         from orgs o join memberships m on m.org_id = o.id
         where m.user_id = $1
         order by o.created_at desc, o.id desc",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(orgs)
}

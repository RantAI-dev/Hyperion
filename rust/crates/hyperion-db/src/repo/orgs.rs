//! Orgs (the tenant) and who belongs to them.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::identity::{Org, OrgWithRole};

/// Creates an org with a unique slug. Not provisioned: no host owns it.
///
/// # Errors
/// `DbError::Conflict` when the slug or external id is taken.
pub async fn create(
    conn: &mut PgConnection,
    slug: &str,
    name: &str,
    external_id: Option<&str>,
) -> Result<Org, DbError> {
    create_provisioned(&mut *conn, None, slug, name, external_id).await
}

/// Creates an org owned by the host that provisioned it; `provisioned_by` is that host's org.
///
/// # Errors
/// `DbError::Conflict` when the slug or the host's external id is taken.
pub async fn create_provisioned(
    conn: &mut PgConnection,
    provisioned_by: Option<Uuid>,
    slug: &str,
    name: &str,
    external_id: Option<&str>,
) -> Result<Org, DbError> {
    let org = sqlx::query_as::<_, Org>(
        "insert into orgs (id, slug, name, external_id, provisioned_by_org_id)
         values ($1, $2, $3, $4, $5) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(slug)
    .bind(name)
    .bind(external_id)
    .bind(provisioned_by)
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

/// Every org id, for the scheduled retention sweep that works one tenant at a time.
///
/// # Errors
/// A driver error.
pub async fn all_ids(conn: &mut PgConnection) -> Result<Vec<Uuid>, DbError> {
    let ids = sqlx::query_scalar::<_, Uuid>("select id from orgs order by created_at, id")
        .fetch_all(&mut *conn)
        .await?;
    Ok(ids)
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

/// Provisions an org for one host: creates it the first time and updates its name afterwards. The
/// lookup key is `(provisioned_by, external_id)`, so another host's id is not found. The slug is
/// only used on create; a rename leaves the slug alone so links keep working. The second value
/// says whether this call created it.
///
/// # Errors
/// `DbError::Conflict` when the slug or the host's external id is taken.
pub async fn upsert_by_external_id(
    conn: &mut PgConnection,
    provisioned_by: Option<Uuid>,
    external_id: &str,
    name: &str,
    slug: &str,
) -> Result<(Org, bool), DbError> {
    if let Some(org) = find_by_external_id(&mut *conn, provisioned_by, external_id).await? {
        let org = sqlx::query_as::<_, Org>("update orgs set name = $2 where id = $1 returning *")
            .bind(org.id)
            .bind(name)
            .fetch_one(&mut *conn)
            .await?;
        return Ok((org, false));
    }
    let org = create_provisioned(&mut *conn, provisioned_by, slug, name, Some(external_id)).await?;
    Ok((org, true))
}

/// Finds an org by the id its host platform gave it, inside that host's provisioning scope.
///
/// # Errors
/// A driver error.
pub async fn find_by_external_id(
    conn: &mut PgConnection,
    provisioned_by: Option<Uuid>,
    external_id: &str,
) -> Result<Option<Org>, DbError> {
    let org = sqlx::query_as::<_, Org>(
        "select * from orgs
         where provisioned_by_org_id is not distinct from $1 and external_id = $2",
    )
    .bind(provisioned_by)
    .bind(external_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(org)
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
         where m.user_id = $1 and not m.is_suspended
         order by o.created_at desc, o.id desc",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(orgs)
}

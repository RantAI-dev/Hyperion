//! Membership of an org and the role that decides what a person may do there.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::identity::{Member, Membership};

/// Roles, most powerful first.
pub const OWNER: &str = "owner";

/// The membership row an access check needs, including the SCIM suspension flag.
#[derive(Debug, Clone)]
pub struct MembershipAccess {
    pub role: String,
    pub is_suspended: bool,
}

/// One org a person belongs to, including a suspended one, for a route that must say why it
/// refused. `/v1/me` uses [`crate::repo::orgs::list_for_user`], which leaves suspended orgs out.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct UserMembership {
    pub org_id: Uuid,
    pub role: String,
    pub is_suspended: bool,
}

/// Every org the person belongs to, including suspended memberships.
///
/// # Errors
/// A driver error.
pub async fn for_user(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<Vec<UserMembership>, DbError> {
    let rows = sqlx::query_as::<_, UserMembership>(
        "select org_id, role, is_suspended from memberships
         where user_id = $1 order by created_at desc, org_id desc",
    )
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

/// The oldest organisation this person belongs to, for a global setting that must be audited
/// somewhere; `None` when they belong to none.
///
/// # Errors
/// A driver error.
pub async fn first_org_for_user(
    conn: &mut PgConnection,
    user_id: Uuid,
) -> Result<Option<Uuid>, DbError> {
    let org = sqlx::query_scalar::<_, Uuid>(
        "select org_id from memberships where user_id = $1 order by created_at, org_id limit 1",
    )
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(org)
}

pub async fn add(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
    role: &str,
) -> Result<Membership, DbError> {
    let membership = sqlx::query_as::<_, Membership>(
        "insert into memberships (id, org_id, user_id, role) values ($1, $2, $3, $4)
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(user_id)
    .bind(role)
    .fetch_one(&mut *conn)
    .await?;
    Ok(membership)
}

/// The user's role in the org, if they are an active member. A membership suspended by SCIM grants
/// nothing, so every access check goes through this function.
///
/// # Errors
/// A driver error.
pub async fn role_of(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<Option<String>, DbError> {
    let role = sqlx::query_scalar::<_, String>(
        "select role from memberships
         where org_id = $1 and user_id = $2 and not is_suspended",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(role)
}

/// The membership row and whether SCIM suspended it; `None` when the person is not a member.
///
/// # Errors
/// A driver error.
pub async fn access_of(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<Option<MembershipAccess>, DbError> {
    let access = sqlx::query_as::<_, (String, bool)>(
        "select role, is_suspended from memberships where org_id = $1 and user_id = $2",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    .map(|(role, is_suspended)| MembershipAccess { role, is_suspended });
    Ok(access)
}

/// The same membership row locked for the rest of the transaction, so role and suspension writes
/// serialize with each other.
///
/// # Errors
/// A driver error.
pub async fn lock_access(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<Option<MembershipAccess>, DbError> {
    let access = sqlx::query_as::<_, (String, bool)>(
        "select role, is_suspended from memberships
         where org_id = $1 and user_id = $2 for update",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    .map(|(role, is_suspended)| MembershipAccess { role, is_suspended });
    Ok(access)
}

/// Suspends or restores a membership. The row is kept so reactivation restores the same role.
///
/// # Errors
/// `DbError::NotFound` when the person is not a member.
pub async fn set_suspended(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
    is_suspended: bool,
) -> Result<Membership, DbError> {
    let membership = sqlx::query_as::<_, Membership>(
        "update memberships set is_suspended = $3
         where org_id = $1 and user_id = $2 returning *",
    )
    .bind(org_id)
    .bind(user_id)
    .bind(is_suspended)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(membership)
}

/// Members of an org with the email and name the team screen shows.
///
/// # Errors
/// A driver error.
pub async fn list(conn: &mut PgConnection, org_id: Uuid) -> Result<Vec<Member>, DbError> {
    let members = sqlx::query_as::<_, Member>(
        "select m.id, m.user_id, m.role, u.email, u.name, m.is_suspended,
                exists (
                  select 1
                  from scim_group_members gm
                  join scim_groups g on g.org_id = gm.org_id and g.id = gm.group_id
                  where gm.org_id = m.org_id and gm.user_id = m.user_id and g.role is not null
                ) as is_role_from_groups,
                m.created_at
         from memberships m join users u on u.id = m.user_id
         where m.org_id = $1
         order by m.created_at, m.id",
    )
    .bind(org_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(members)
}

/// The membership row locked for a role change, so two admins cannot overwrite each other.
///
/// # Errors
/// `DbError::NotFound` when the person is not a member.
pub async fn lock(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<Membership, DbError> {
    let membership = sqlx::query_as::<_, Membership>(
        "select * from memberships where org_id = $1 and user_id = $2 for update",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(membership)
}

/// Changes a member's role.
///
/// # Errors
/// `DbError::NotFound` when the membership does not exist.
pub async fn update_role(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
    role: &str,
) -> Result<Membership, DbError> {
    let membership = sqlx::query_as::<_, Membership>(
        "update memberships set role = $3 where org_id = $1 and user_id = $2 returning *",
    )
    .bind(org_id)
    .bind(user_id)
    .bind(role)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(membership)
}

/// Removes a member, unless they are the last owner of the org.
///
/// # Errors
/// `DbError::Conflict("last_owner")` when the org would be left without an owner; `NotFound` when
/// the membership does not exist.
pub async fn remove(conn: &mut PgConnection, org_id: Uuid, user_id: Uuid) -> Result<(), DbError> {
    let role = sqlx::query_scalar::<_, String>(
        "select role from memberships where org_id = $1 and user_id = $2",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    if role == OWNER {
        let owners = sqlx::query_scalar::<_, i64>(
            "select count(*) from memberships where org_id = $1 and role = 'owner'",
        )
        .bind(org_id)
        .fetch_one(&mut *conn)
        .await?;
        if owners <= 1 {
            return Err(DbError::Conflict("last_owner".to_owned()));
        }
    }
    sqlx::query("delete from memberships where org_id = $1 and user_id = $2")
        .bind(org_id)
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

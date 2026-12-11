//! SCIM repositories: tokens, the per-org user mapping, groups and their members, and the role a
//! mapped group grants. Every tenant query also filters by `org_id` on top of row-level security.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::scim::{
    ScimGroup, ScimGroupMemberRecord, ScimGroupSummary, ScimToken, ScimTokenLookup, ScimUser,
    ScimUserRecord,
};
use crate::page::{Cursor, Page, PageRequest, build};

/// What a new SCIM token needs; the caller hashes and prefixes the secret.
pub struct NewScimToken<'a> {
    pub org_id: Uuid,
    pub name: &'a str,
    pub prefix: &'a str,
    pub token_hash: &'a str,
    pub created_by: Option<Uuid>,
}

/// Stores a token.
///
/// # Errors
/// `DbError::Conflict` when the hash already exists (astronomically unlikely).
pub async fn create_token(
    conn: &mut PgConnection,
    new: &NewScimToken<'_>,
) -> Result<ScimToken, DbError> {
    let token = sqlx::query_as::<_, ScimToken>(
        "insert into scim_tokens (id, org_id, name, prefix, token_hash, created_by)
         values ($1, $2, $3, $4, $5, $6) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(new.org_id)
    .bind(new.name)
    .bind(new.prefix)
    .bind(new.token_hash)
    .bind(new.created_by)
    .fetch_one(&mut *conn)
    .await?;
    Ok(token)
}

/// One page of the tenant's tokens, newest first. The hash is never selected.
///
/// # Errors
/// A driver error.
pub async fn list_tokens(
    conn: &mut PgConnection,
    org_id: Uuid,
    request: &PageRequest,
) -> Result<Page<ScimToken>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, ScimToken>(
        "select id, org_id, name, prefix, '' as token_hash, last_used_at, revoked_at,
                created_at, updated_at
         from scim_tokens
         where org_id = $1
           and ($2::timestamptz is null or (created_at, id) < ($2, $3::uuid))
         order by created_at desc, id desc
         limit $4",
    )
    .bind(org_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |token| Cursor {
        created_at: token.created_at,
        id: token.id,
    }))
}

/// One token of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get_token(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<ScimToken>, DbError> {
    let token = sqlx::query_as::<_, ScimToken>(
        "select id, org_id, name, prefix, '' as token_hash, last_used_at, revoked_at,
                created_at, updated_at
         from scim_tokens where org_id = $1 and id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(token)
}

/// Revokes a token; a revoked token no longer authenticates.
///
/// # Errors
/// `DbError::NotFound` when the token does not exist in this tenant.
pub async fn revoke_token(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<ScimToken, DbError> {
    let token = sqlx::query_as::<_, ScimToken>(
        "update scim_tokens set revoked_at = now()
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(token)
}

/// Resolves a token before the tenant is known, through the security-definer function.
///
/// # Errors
/// A driver error.
pub async fn lookup_token(
    conn: &mut PgConnection,
    token_hash: &str,
) -> Result<Option<ScimTokenLookup>, DbError> {
    let token = sqlx::query_as::<_, ScimTokenLookup>(
        "select id, org_id from hyperion_lookup_scim_token($1)",
    )
    .bind(token_hash)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(token)
}

/// Records that a token was used.
///
/// # Errors
/// A driver error.
pub async fn touch_token(conn: &mut PgConnection, id: Uuid) -> Result<(), DbError> {
    sqlx::query("select hyperion_touch_scim_token($1)")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// The filters a SCIM list accepts. At most one is set, because SCIM filter support is `eq` only.
#[derive(Debug, Default, Clone)]
pub struct ScimUserFilter {
    pub user_name: Option<String>,
    pub display_name: Option<String>,
    pub external_id: Option<String>,
    pub id: Option<String>,
    pub active: Option<bool>,
}

/// One SCIM user of the tenant, joined with the membership that decides its access.
///
/// # Errors
/// A driver error.
pub async fn get_user(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<ScimUserRecord>, DbError> {
    let user = sqlx::query_as::<_, ScimUserRecord>(
        "select s.id, s.org_id, s.user_id, s.user_name, s.display_name,
                s.external_id, s.given_name, s.family_name, m.is_suspended,
                s.created_at, s.updated_at
         from scim_users s
         join memberships m on m.org_id = s.org_id and m.user_id = s.user_id
         where s.org_id = $1 and s.id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(user)
}

/// The same row, locked for the rest of the transaction. Every `PUT`, `PATCH` and `DELETE` takes
/// this lock before reading, so two concurrent writes cannot rewrite each other.
///
/// # Errors
/// A driver error.
pub async fn lock_user(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<ScimUserRecord>, DbError> {
    let user = sqlx::query_as::<_, ScimUserRecord>(
        "select s.id, s.org_id, s.user_id, s.user_name, s.display_name,
                s.external_id, s.given_name, s.family_name, m.is_suspended,
                s.created_at, s.updated_at
         from scim_users s
         join memberships m on m.org_id = s.org_id and m.user_id = s.user_id
         where s.org_id = $1 and s.id = $2
         for update of s",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(user)
}

/// The SCIM user for a userName in this org, matched case-insensitively.
///
/// # Errors
/// A driver error.
pub async fn find_user_by_name(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_name: &str,
) -> Result<Option<ScimUserRecord>, DbError> {
    let user = sqlx::query_as::<_, ScimUserRecord>(
        "select s.id, s.org_id, s.user_id, s.user_name, s.display_name,
                s.external_id, s.given_name, s.family_name, m.is_suspended,
                s.created_at, s.updated_at
         from scim_users s
         join memberships m on m.org_id = s.org_id and m.user_id = s.user_id
         where s.org_id = $1 and lower(s.user_name) = lower($2)",
    )
    .bind(org_id)
    .bind(user_name)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(user)
}

/// One page of the tenant's SCIM users and the total the filter matched.
///
/// # Errors
/// A driver error.
pub async fn list_users(
    conn: &mut PgConnection,
    org_id: Uuid,
    filter: &ScimUserFilter,
    offset: i64,
    limit: i64,
) -> Result<(Vec<ScimUserRecord>, i64), DbError> {
    let rows = sqlx::query_as::<_, ScimUserRecord>(
        "select s.id, s.org_id, s.user_id, s.user_name, s.display_name,
                s.external_id, s.given_name, s.family_name, m.is_suspended,
                s.created_at, s.updated_at
         from scim_users s
         join memberships m on m.org_id = s.org_id and m.user_id = s.user_id
         where s.org_id = $1
           and ($2::text is null or lower(s.user_name) = lower($2::text))
           and ($3::text is null or lower(s.display_name) = lower($3::text))
           and ($4::text is null or s.external_id = $4::text)
           and ($5::text is null or s.id::text = $5::text)
           and ($6::boolean is null or (not m.is_suspended) = $6::boolean)
         order by s.created_at, s.id
         limit $7 offset $8",
    )
    .bind(org_id)
    .bind(filter.user_name.as_deref())
    .bind(filter.display_name.as_deref())
    .bind(filter.external_id.as_deref())
    .bind(filter.id.as_deref())
    .bind(filter.active)
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *conn)
    .await?;
    let total = sqlx::query_scalar::<_, i64>(
        "select count(*)
         from scim_users s
         join memberships m on m.org_id = s.org_id and m.user_id = s.user_id
         where s.org_id = $1
           and ($2::text is null or lower(s.user_name) = lower($2::text))
           and ($3::text is null or lower(s.display_name) = lower($3::text))
           and ($4::text is null or s.external_id = $4::text)
           and ($5::text is null or s.id::text = $5::text)
           and ($6::boolean is null or (not m.is_suspended) = $6::boolean)",
    )
    .bind(org_id)
    .bind(filter.user_name.as_deref())
    .bind(filter.display_name.as_deref())
    .bind(filter.external_id.as_deref())
    .bind(filter.id.as_deref())
    .bind(filter.active)
    .fetch_one(&mut *conn)
    .await?;
    Ok((rows, total))
}

/// The per-org SCIM attributes one write carries. They never reach the global `users` row.
pub struct ScimUserAttributes<'a> {
    pub user_name: &'a str,
    pub display_name: &'a str,
    pub external_id: Option<&'a str>,
    pub given_name: Option<&'a str>,
    pub family_name: Option<&'a str>,
}

/// Stores the SCIM resource for an existing Hyperion user. The caller has already created the
/// global account when it was new; this row is the only place a later SCIM write touches.
///
/// # Errors
/// `DbError::Conflict` when the user is already mapped in this org or the external id is taken.
pub async fn create_user(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
    attributes: &ScimUserAttributes<'_>,
) -> Result<ScimUser, DbError> {
    let user = sqlx::query_as::<_, ScimUser>(
        "insert into scim_users
           (id, org_id, user_id, user_name, display_name, external_id, given_name, family_name)
         values ($1, $2, $3, $4, $5, $6, $7, $8) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(user_id)
    .bind(attributes.user_name)
    .bind(attributes.display_name)
    .bind(attributes.external_id)
    .bind(attributes.given_name)
    .bind(attributes.family_name)
    .fetch_one(&mut *conn)
    .await?;
    Ok(user)
}

/// Replaces the per-org attributes a SCIM `PUT` or `PATCH` carries. It never touches `users`.
///
/// # Errors
/// `DbError::Conflict` when the external id is taken; `NotFound` when the SCIM user is gone.
pub async fn update_user_attributes(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    attributes: &ScimUserAttributes<'_>,
) -> Result<ScimUser, DbError> {
    let user = sqlx::query_as::<_, ScimUser>(
        "update scim_users
         set user_name = $3, display_name = $4, external_id = $5,
             given_name = $6, family_name = $7
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(attributes.user_name)
    .bind(attributes.display_name)
    .bind(attributes.external_id)
    .bind(attributes.given_name)
    .bind(attributes.family_name)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(user)
}

/// Deletes one SCIM user; its group membership rows are deleted by the caller in the same
/// transaction so the role can be recomputed for each affected user.
///
/// # Errors
/// A driver error.
pub async fn delete_user(conn: &mut PgConnection, org_id: Uuid, id: Uuid) -> Result<bool, DbError> {
    let result = sqlx::query("delete from scim_users where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// The groups a user belongs to, as `(group id, display name)`.
///
/// # Errors
/// A driver error.
pub async fn groups_for_user(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<Vec<(Uuid, String)>, DbError> {
    let groups = sqlx::query_as::<_, (Uuid, String)>(
        "select g.id, g.display_name
         from scim_group_members gm
         join scim_groups g on g.org_id = gm.org_id and g.id = gm.group_id
         where gm.org_id = $1 and gm.user_id = $2
         order by g.display_name, g.id",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(groups)
}

/// The filters a SCIM group list accepts.
#[derive(Debug, Default, Clone)]
pub struct ScimGroupFilter {
    pub display_name: Option<String>,
    pub external_id: Option<String>,
    pub id: Option<String>,
}

/// One page of the tenant's groups and the total the filter matched.
///
/// # Errors
/// A driver error.
pub async fn list_groups(
    conn: &mut PgConnection,
    org_id: Uuid,
    filter: &ScimGroupFilter,
    offset: i64,
    limit: i64,
) -> Result<(Vec<ScimGroup>, i64), DbError> {
    let rows = sqlx::query_as::<_, ScimGroup>(
        "select * from scim_groups
         where org_id = $1
           and ($2::text is null or lower(display_name) = lower($2::text))
           and ($3::text is null or external_id = $3::text)
           and ($4::text is null or id::text = $4::text)
         order by created_at, id
         limit $5 offset $6",
    )
    .bind(org_id)
    .bind(filter.display_name.as_deref())
    .bind(filter.external_id.as_deref())
    .bind(filter.id.as_deref())
    .bind(limit)
    .bind(offset)
    .fetch_all(&mut *conn)
    .await?;
    let total = sqlx::query_scalar::<_, i64>(
        "select count(*) from scim_groups
         where org_id = $1
           and ($2::text is null or lower(display_name) = lower($2::text))
           and ($3::text is null or external_id = $3::text)
           and ($4::text is null or id::text = $4::text)",
    )
    .bind(org_id)
    .bind(filter.display_name.as_deref())
    .bind(filter.external_id.as_deref())
    .bind(filter.id.as_deref())
    .fetch_one(&mut *conn)
    .await?;
    Ok((rows, total))
}

/// One page of the tenant's groups with their member counts, newest first, for the admin screen.
///
/// # Errors
/// A driver error.
pub async fn group_summaries(
    conn: &mut PgConnection,
    org_id: Uuid,
    request: &PageRequest,
) -> Result<Page<ScimGroupSummary>, DbError> {
    let (after_at, after_id) = request.after();
    let rows = sqlx::query_as::<_, ScimGroupSummary>(
        "select g.id, g.org_id, g.external_id, g.display_name, g.role,
                (select count(*) from scim_group_members m where m.group_id = g.id)
                  as member_count,
                g.created_at, g.updated_at
         from scim_groups g
         where g.org_id = $1
           and ($2::timestamptz is null or (g.created_at, g.id) < ($2, $3::uuid))
         order by g.created_at desc, g.id desc
         limit $4",
    )
    .bind(org_id)
    .bind(after_at)
    .bind(after_id)
    .bind(request.fetch_limit())
    .fetch_all(&mut *conn)
    .await?;
    Ok(build(rows, request, |group| Cursor {
        created_at: group.created_at,
        id: group.id,
    }))
}

/// One group with its member count, for the mapping endpoint's response.
///
/// # Errors
/// A driver error.
pub async fn get_group_summary(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<ScimGroupSummary>, DbError> {
    let group = sqlx::query_as::<_, ScimGroupSummary>(
        "select g.id, g.org_id, g.external_id, g.display_name, g.role,
                (select count(*) from scim_group_members m where m.group_id = g.id)
                  as member_count,
                g.created_at, g.updated_at
         from scim_groups g
         where g.org_id = $1 and g.id = $2",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(group)
}

/// One group of the tenant.
///
/// # Errors
/// A driver error.
pub async fn get_group(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<ScimGroup>, DbError> {
    let group =
        sqlx::query_as::<_, ScimGroup>("select * from scim_groups where org_id = $1 and id = $2")
            .bind(org_id)
            .bind(id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(group)
}

/// The same group, locked for the rest of the transaction. Group `PUT`, `PATCH` and `DELETE` take
/// this lock before reading members, so concurrent member edits serialize.
///
/// # Errors
/// A driver error.
pub async fn lock_group(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<Option<ScimGroup>, DbError> {
    let group = sqlx::query_as::<_, ScimGroup>(
        "select * from scim_groups where org_id = $1 and id = $2 for update",
    )
    .bind(org_id)
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(group)
}

/// Stores a group.
///
/// # Errors
/// `DbError::Conflict` when the external id is taken in this org.
pub async fn create_group(
    conn: &mut PgConnection,
    org_id: Uuid,
    external_id: Option<&str>,
    display_name: &str,
) -> Result<ScimGroup, DbError> {
    let group = sqlx::query_as::<_, ScimGroup>(
        "insert into scim_groups (id, org_id, external_id, display_name)
         values ($1, $2, $3, $4) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(external_id)
    .bind(display_name)
    .fetch_one(&mut *conn)
    .await?;
    Ok(group)
}

/// Replaces the attributes a SCIM `PUT` carries.
///
/// # Errors
/// `DbError::Conflict` when the external id is taken; `NotFound` when the group is gone.
pub async fn update_group(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    external_id: Option<&str>,
    display_name: &str,
) -> Result<ScimGroup, DbError> {
    let group = sqlx::query_as::<_, ScimGroup>(
        "update scim_groups set external_id = $3, display_name = $4
         where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(external_id)
    .bind(display_name)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(group)
}

/// Sets the role a group grants, or removes the mapping with `None`.
///
/// # Errors
/// `DbError::NotFound` when the group is gone.
pub async fn set_group_role(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
    role: Option<&str>,
) -> Result<ScimGroup, DbError> {
    let group = sqlx::query_as::<_, ScimGroup>(
        "update scim_groups set role = $3 where org_id = $1 and id = $2 returning *",
    )
    .bind(org_id)
    .bind(id)
    .bind(role)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(group)
}

/// Deletes a group; its member rows cascade.
///
/// # Errors
/// A driver error.
pub async fn delete_group(
    conn: &mut PgConnection,
    org_id: Uuid,
    id: Uuid,
) -> Result<bool, DbError> {
    let result = sqlx::query("delete from scim_groups where org_id = $1 and id = $2")
        .bind(org_id)
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// The members of one group, joined with their SCIM resource id and email.
///
/// # Errors
/// A driver error.
pub async fn group_members(
    conn: &mut PgConnection,
    org_id: Uuid,
    group_id: Uuid,
) -> Result<Vec<ScimGroupMemberRecord>, DbError> {
    let members = sqlx::query_as::<_, ScimGroupMemberRecord>(
        "select gm.group_id, gm.user_id, s.id as scim_user_id, u.email as user_name
         from scim_group_members gm
         join scim_users s on s.org_id = gm.org_id and s.user_id = gm.user_id
         join users u on u.id = gm.user_id
         where gm.org_id = $1 and gm.group_id = $2
         order by u.email, s.id",
    )
    .bind(org_id)
    .bind(group_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(members)
}

/// The Hyperion user ids in a group, for recomputing roles before the group is changed.
///
/// # Errors
/// A driver error.
pub async fn group_user_ids(
    conn: &mut PgConnection,
    org_id: Uuid,
    group_id: Uuid,
) -> Result<Vec<Uuid>, DbError> {
    let ids = sqlx::query_scalar::<_, Uuid>(
        "select user_id from scim_group_members where org_id = $1 and group_id = $2",
    )
    .bind(org_id)
    .bind(group_id)
    .fetch_all(&mut *conn)
    .await?;
    Ok(ids)
}

/// Replaces every member of a group.
///
/// # Errors
/// A driver error.
pub async fn replace_group_members(
    conn: &mut PgConnection,
    org_id: Uuid,
    group_id: Uuid,
    user_ids: &[Uuid],
) -> Result<(), DbError> {
    sqlx::query("delete from scim_group_members where org_id = $1 and group_id = $2")
        .bind(org_id)
        .bind(group_id)
        .execute(&mut *conn)
        .await?;
    add_group_members(conn, org_id, group_id, user_ids).await
}

/// Adds members, ignoring ones already present.
///
/// # Errors
/// A driver error.
pub async fn add_group_members(
    conn: &mut PgConnection,
    org_id: Uuid,
    group_id: Uuid,
    user_ids: &[Uuid],
) -> Result<(), DbError> {
    for user_id in user_ids {
        sqlx::query(
            "insert into scim_group_members (id, org_id, group_id, user_id)
             values ($1, $2, $3, $4)
             on conflict (group_id, user_id) do nothing",
        )
        .bind(Uuid::now_v7())
        .bind(org_id)
        .bind(group_id)
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    }
    Ok(())
}

/// Removes every group membership of one user.
///
/// # Errors
/// A driver error.
pub async fn delete_group_members_for_user(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<u64, DbError> {
    let result = sqlx::query("delete from scim_group_members where org_id = $1 and user_id = $2")
        .bind(org_id)
        .bind(user_id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected())
}

/// Removes one member.
///
/// # Errors
/// A driver error.
pub async fn remove_group_member(
    conn: &mut PgConnection,
    org_id: Uuid,
    group_id: Uuid,
    user_id: Uuid,
) -> Result<bool, DbError> {
    let result = sqlx::query(
        "delete from scim_group_members
         where org_id = $1 and group_id = $2 and user_id = $3",
    )
    .bind(org_id)
    .bind(group_id)
    .bind(user_id)
    .execute(&mut *conn)
    .await?;
    Ok(result.rows_affected() > 0)
}

/// The role a person gets when SCIM first provisions them: the SSO connection's default, else
/// `member`. Later, only a mapped group changes it; removing the last mapped group leaves the
/// current role alone.
///
/// # Errors
/// A driver error.
pub async fn default_role(conn: &mut PgConnection, org_id: Uuid) -> Result<String, DbError> {
    let role = sqlx::query_scalar::<_, String>(
        "select default_role from sso_connections where org_id = $1",
    )
    .bind(org_id)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(role.unwrap_or_else(|| "member".to_owned()))
}

/// True while the person belongs to at least one group mapped to a role, so an admin cannot set
/// their role without contradicting the identity provider.
///
/// # Errors
/// A driver error.
pub async fn has_mapped_group(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<bool, DbError> {
    let found = sqlx::query_scalar::<_, bool>(
        "select exists (
           select 1
           from scim_group_members gm
           join scim_groups g on g.org_id = gm.org_id and g.id = gm.group_id
           where gm.org_id = $1 and gm.user_id = $2 and g.role is not null
         )",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(found)
}

/// Recomputes the membership role from the groups the user is in. The highest mapped role wins
/// while the person is in a mapped group; with none their current role stays. An owner is never
/// changed. The membership row is locked first so concurrent group edits cannot leave a stale
/// role. Returns the role now held, or `None` when the user is not a member.
///
/// # Errors
/// A driver error.
pub async fn recompute_role(
    conn: &mut PgConnection,
    org_id: Uuid,
    user_id: Uuid,
) -> Result<Option<String>, DbError> {
    let current = sqlx::query_scalar::<_, String>(
        "select role from memberships where org_id = $1 and user_id = $2 for update",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some(current) = current else {
        return Ok(None);
    };
    if current == "owner" {
        return Ok(Some(current));
    }
    let rank = sqlx::query_scalar::<_, Option<i32>>(
        "select max(case g.role
                      when 'admin' then 3
                      when 'member' then 2
                      when 'viewer' then 1
                    end)
         from scim_group_members gm
         join scim_groups g on g.org_id = gm.org_id and g.id = gm.group_id
         where gm.org_id = $1 and gm.user_id = $2 and g.role is not null",
    )
    .bind(org_id)
    .bind(user_id)
    .fetch_one(&mut *conn)
    .await?;
    let Some(rank) = rank else {
        return Ok(Some(current));
    };
    let role = match rank {
        3 => "admin",
        2 => "member",
        _ => "viewer",
    };
    if role != current {
        sqlx::query("update memberships set role = $3 where org_id = $1 and user_id = $2")
            .bind(org_id)
            .bind(user_id)
            .bind(role)
            .execute(&mut *conn)
            .await?;
    }
    Ok(Some(role.to_owned()))
}

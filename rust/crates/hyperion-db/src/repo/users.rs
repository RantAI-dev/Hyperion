//! Users: the bootstrap of the first instance admin.
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::identity::User;

/// Creates a user. The email is unique case-insensitively.
///
/// # Errors
/// `DbError::Conflict` when the email is taken.
pub async fn create(
    conn: &mut PgConnection,
    email: &str,
    name: &str,
    password_hash: &str,
) -> Result<User, DbError> {
    let user = sqlx::query_as::<_, User>(
        "insert into users (id, email, name, password_hash) values ($1, $2, $3, $4) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(email)
    .bind(name)
    .bind(password_hash)
    .fetch_one(&mut *conn)
    .await?;
    Ok(user)
}

/// Creates a user who signs in only through an identity provider, so it has no password.
///
/// # Errors
/// `DbError::Conflict` when the email is taken.
pub async fn create_without_password(
    conn: &mut PgConnection,
    email: &str,
    name: &str,
) -> Result<User, DbError> {
    let user = sqlx::query_as::<_, User>(
        "insert into users (id, email, name) values ($1, $2, $3) returning *",
    )
    .bind(Uuid::now_v7())
    .bind(email)
    .bind(name)
    .fetch_one(&mut *conn)
    .await?;
    Ok(user)
}

/// Finds a user by email, ignoring case.
///
/// # Errors
/// A driver error.
pub async fn by_email(conn: &mut PgConnection, email: &str) -> Result<Option<User>, DbError> {
    let user = sqlx::query_as::<_, User>("select * from users where lower(email) = lower($1)")
        .bind(email)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(user)
}

/// Finds a user by id.
///
/// # Errors
/// A driver error.
pub async fn by_id(conn: &mut PgConnection, id: Uuid) -> Result<Option<User>, DbError> {
    let user = sqlx::query_as::<_, User>("select * from users where id = $1")
        .bind(id)
        .fetch_optional(&mut *conn)
        .await?;
    Ok(user)
}

/// Changes the email and name an identity provider provisioned. The email stays unique
/// case-insensitively across the instance.
///
/// # Errors
/// `DbError::Conflict` when the email is taken; `NotFound` when the user is gone.
pub async fn update_identity(
    conn: &mut PgConnection,
    id: Uuid,
    email: &str,
    name: &str,
) -> Result<User, DbError> {
    let user = sqlx::query_as::<_, User>(
        "update users set email = $2, name = $3 where id = $1 returning *",
    )
    .bind(id)
    .bind(email)
    .bind(name)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(user)
}

/// How many users exist; zero means the instance is unclaimed and the next sign-up is its owner.
///
/// # Errors
/// A driver error.
pub async fn count(conn: &mut PgConnection) -> Result<i64, DbError> {
    let count = sqlx::query_scalar::<_, i64>("select count(*) from users")
        .fetch_one(&mut *conn)
        .await?;
    Ok(count)
}

/// Promotes a user to instance admin; used by the bootstrap path only.
///
/// # Errors
/// `DbError::NotFound` when the user does not exist.
pub async fn set_instance_admin(
    conn: &mut PgConnection,
    id: Uuid,
    is_admin: bool,
) -> Result<User, DbError> {
    let user = sqlx::query_as::<_, User>(
        "update users set is_instance_admin = $2 where id = $1 returning *",
    )
    .bind(id)
    .bind(is_admin)
    .fetch_optional(&mut *conn)
    .await?
    .ok_or(DbError::NotFound)?;
    Ok(user)
}

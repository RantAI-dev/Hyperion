//! OpenID Connect: the per-org connection, the identities linked to it and the login attempts in
//! flight. The client secret is a sealed column; nothing here decrypts or logs it.

use chrono::{DateTime, Utc};
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::DbError;
use crate::models::identity::{SsoConnection, SsoIdentity, SsoLoginAttempt};

/// The values a create or a replace writes. The ciphertext is already sealed by the caller.
pub struct ConnectionInput<'a> {
    pub org_id: Uuid,
    pub issuer: &'a str,
    pub client_id: &'a str,
    pub client_secret_ciphertext: &'a [u8],
    pub default_role: &'a str,
    pub is_required: bool,
    pub is_enabled: bool,
}

/// Creates the org's connection or replaces it in place, keeping its id so linked identities stay
/// linked when the issuer did not change.
///
/// # Errors
/// `DbError::Conflict` when another connection already holds the org; a driver error otherwise.
pub async fn upsert_connection(
    conn: &mut PgConnection,
    input: &ConnectionInput<'_>,
) -> Result<SsoConnection, DbError> {
    let connection = sqlx::query_as::<_, SsoConnection>(
        "insert into sso_connections
           (id, org_id, issuer, client_id, client_secret_ciphertext, default_role,
            is_required, is_enabled)
         values ($1, $2, $3, $4, $5, $6, $7, $8)
         on conflict (org_id) do update set
           issuer = excluded.issuer,
           client_id = excluded.client_id,
           client_secret_ciphertext = excluded.client_secret_ciphertext,
           default_role = excluded.default_role,
           is_required = excluded.is_required,
           is_enabled = excluded.is_enabled
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(input.org_id)
    .bind(input.issuer)
    .bind(input.client_id)
    .bind(input.client_secret_ciphertext)
    .bind(input.default_role)
    .bind(input.is_required)
    .bind(input.is_enabled)
    .fetch_one(&mut *conn)
    .await?;
    Ok(connection)
}

/// The org's connection, if it has one.
///
/// # Errors
/// A driver error.
pub async fn connection(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> Result<Option<SsoConnection>, DbError> {
    let connection =
        sqlx::query_as::<_, SsoConnection>("select * from sso_connections where org_id = $1")
            .bind(org_id)
            .fetch_optional(&mut *conn)
            .await?;
    Ok(connection)
}

/// Deletes the org's connection and, through the foreign key, its identities and attempts.
///
/// # Errors
/// A driver error.
pub async fn delete_connection(conn: &mut PgConnection, org_id: Uuid) -> Result<bool, DbError> {
    let result = sqlx::query("delete from sso_connections where org_id = $1")
        .bind(org_id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() > 0)
}

/// Deletes every identity linked to one connection. The subject is only unique inside an issuer,
/// so a connection pointed at another issuer must not keep identities from the old one.
///
/// # Errors
/// A driver error.
pub async fn delete_identities(
    conn: &mut PgConnection,
    connection_id: Uuid,
) -> Result<u64, DbError> {
    let result = sqlx::query("delete from sso_identities where connection_id = $1")
        .bind(connection_id)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected())
}

/// The user an IdP subject is already linked to.
///
/// # Errors
/// A driver error.
pub async fn identity_user(
    conn: &mut PgConnection,
    connection_id: Uuid,
    subject: &str,
) -> Result<Option<Uuid>, DbError> {
    let user = sqlx::query_scalar::<_, Uuid>(
        "select user_id from sso_identities
         where connection_id = $1 and subject = $2",
    )
    .bind(connection_id)
    .bind(subject)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(user)
}

/// Links an IdP subject to a user. A repeated link is the same link, not an error.
///
/// # Errors
/// A driver error.
pub async fn link_identity(
    conn: &mut PgConnection,
    org_id: Uuid,
    connection_id: Uuid,
    subject: &str,
    user_id: Uuid,
) -> Result<SsoIdentity, DbError> {
    let identity = sqlx::query_as::<_, SsoIdentity>(
        "insert into sso_identities (id, org_id, connection_id, subject, user_id)
         values ($1, $2, $3, $4, $5)
         on conflict (connection_id, subject) do update set user_id = excluded.user_id
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(org_id)
    .bind(connection_id)
    .bind(subject)
    .bind(user_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(identity)
}

/// One flow to start.
pub struct AttemptInput<'a> {
    pub org_id: Uuid,
    pub connection_id: Uuid,
    pub state_hash: &'a str,
    pub code_verifier: &'a str,
    pub nonce: &'a str,
    pub return_to: &'a str,
    pub expires_at: DateTime<Utc>,
}

/// Stores a pending flow.
///
/// # Errors
/// A driver error.
pub async fn create_attempt(
    conn: &mut PgConnection,
    input: &AttemptInput<'_>,
) -> Result<SsoLoginAttempt, DbError> {
    let attempt = sqlx::query_as::<_, SsoLoginAttempt>(
        "insert into sso_login_attempts
           (id, org_id, connection_id, state_hash, code_verifier, nonce, return_to, expires_at)
         values ($1, $2, $3, $4, $5, $6, $7, $8)
         returning *",
    )
    .bind(Uuid::now_v7())
    .bind(input.org_id)
    .bind(input.connection_id)
    .bind(input.state_hash)
    .bind(input.code_verifier)
    .bind(input.nonce)
    .bind(input.return_to)
    .bind(input.expires_at)
    .fetch_one(&mut *conn)
    .await?;
    Ok(attempt)
}

/// The flow behind a state the callback carried. Runs before the tenant is known, so it goes
/// through the `security definer` lookup; the caller then works inside that tenant.
///
/// # Errors
/// A driver error.
pub async fn lookup_attempt(
    conn: &mut PgConnection,
    state_hash: &str,
) -> Result<Option<SsoLoginAttempt>, DbError> {
    let attempt = sqlx::query_as::<_, SsoLoginAttempt>(
        "select a.id, a.org_id, a.connection_id, a.state_hash, a.code_verifier, a.nonce,
                a.return_to, a.expires_at, a.created_at, a.updated_at
         from hyperion_lookup_sso_attempt($1) a
         where a.expires_at > now()",
    )
    .bind(state_hash)
    .fetch_optional(&mut *conn)
    .await?;
    Ok(attempt)
}

/// Deletes one flow. `false` means another callback already consumed it: a replayed state.
///
/// # Errors
/// A driver error.
pub async fn consume_attempt(
    conn: &mut PgConnection,
    id: Uuid,
    state_hash: &str,
) -> Result<bool, DbError> {
    let result = sqlx::query("delete from sso_login_attempts where id = $1 and state_hash = $2")
        .bind(id)
        .bind(state_hash)
        .execute(&mut *conn)
        .await?;
    Ok(result.rows_affected() == 1)
}

/// Deletes expired flows for an org, so the table does not grow with abandoned sign-ins.
///
/// # Errors
/// A driver error.
pub async fn delete_expired_attempts(
    conn: &mut PgConnection,
    org_id: Uuid,
) -> Result<u64, DbError> {
    let result =
        sqlx::query("delete from sso_login_attempts where org_id = $1 and expires_at <= now()")
            .bind(org_id)
            .execute(&mut *conn)
            .await?;
    Ok(result.rows_affected())
}

/// True when the org requires SSO for its members.
///
/// # Errors
/// A driver error.
pub async fn requires_sso(conn: &mut PgConnection, org_id: Uuid) -> Result<bool, DbError> {
    let required = sqlx::query_scalar::<_, bool>(
        "select exists (
           select 1 from sso_connections
           where org_id = $1 and is_required and is_enabled
         )",
    )
    .bind(org_id)
    .fetch_one(&mut *conn)
    .await?;
    Ok(required)
}

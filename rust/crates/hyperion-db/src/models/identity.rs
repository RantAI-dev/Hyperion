//! Identity layer: users, sessions, orgs and memberships. These tables are not tenant rows; the
//! caller filters them by the authenticated user or org.
use chrono::{DateTime, Utc};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct User {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    /// Argon2id; never leaves the server.
    #[serde(skip_serializing)]
    pub password_hash: Option<String>,
    pub is_instance_admin: bool,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub id: Uuid,
    pub user_id: Uuid,
    /// SHA-256 of the opaque cookie value; never leaves the server.
    #[serde(skip_serializing)]
    pub token_hash: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub expires_at: DateTime<Utc>,
    pub user_agent: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Org {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub external_id: Option<String>,
    /// The host org that provisioned this one; `None` for an org an instance admin created.
    pub provisioned_by_org_id: Option<Uuid>,
    pub settings: Value,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

/// An org and the role the user has in it, as the sign-in flow needs them.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgWithRole {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub external_id: Option<String>,
    pub settings: Value,
    pub role: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Membership {
    pub id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub role: String,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

/// One organisation's OpenID Connect connection. The client secret stays in the database and is
/// decrypted only where it is sent to the identity provider.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SsoConnection {
    pub id: Uuid,
    pub org_id: Uuid,
    pub issuer: String,
    pub client_id: String,
    pub client_secret_ciphertext: Vec<u8>,
    pub default_role: String,
    pub is_required: bool,
    pub is_enabled: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A user linked to an identity provider subject. A subject is unique only inside its issuer.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SsoIdentity {
    pub id: Uuid,
    pub org_id: Uuid,
    pub connection_id: Uuid,
    pub subject: String,
    pub user_id: Uuid,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// One authorization-code flow in flight. The state is stored as a hash; the PKCE verifier and
/// the nonce are kept only until the callback consumes the row.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct SsoLoginAttempt {
    pub id: Uuid,
    pub org_id: Uuid,
    pub connection_id: Uuid,
    pub state_hash: String,
    pub code_verifier: String,
    pub nonce: String,
    pub return_to: String,
    pub expires_at: DateTime<Utc>,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

/// A member with the name and email the members screen shows.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Member {
    pub id: Uuid,
    pub user_id: Uuid,
    pub role: String,
    pub email: String,
    pub name: String,
    pub is_suspended: bool,
    pub is_role_from_groups: bool,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
}

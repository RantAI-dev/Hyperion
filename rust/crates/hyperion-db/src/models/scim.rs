//! SCIM 2.0 provisioning: per-org tokens, the SCIM id and external id of a user, groups and their
//! members. The token hash never leaves the server.
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScimToken {
    pub id: Uuid,
    pub org_id: Uuid,
    pub name: String,
    pub prefix: String,
    #[serde(skip_serializing)]
    pub token_hash: String,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub last_used_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub revoked_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

/// The minimum a token lookup returns before the tenant is known.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ScimTokenLookup {
    pub id: Uuid,
    pub org_id: Uuid,
}

/// The per-org SCIM resource for one Hyperion user.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScimUser {
    pub id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub user_name: String,
    pub display_name: String,
    pub external_id: Option<String>,
    pub given_name: Option<String>,
    pub family_name: Option<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

/// A SCIM user joined with the person and membership it points at, for the wire resource.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ScimUserRecord {
    pub id: Uuid,
    pub org_id: Uuid,
    pub user_id: Uuid,
    pub user_name: String,
    pub display_name: String,
    pub external_id: Option<String>,
    pub given_name: Option<String>,
    pub family_name: Option<String>,
    pub is_suspended: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScimGroup {
    pub id: Uuid,
    pub org_id: Uuid,
    pub external_id: Option<String>,
    pub display_name: String,
    pub role: Option<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

/// One group and how many members it has, for the admin list.
#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScimGroupSummary {
    pub id: Uuid,
    pub org_id: Uuid,
    pub external_id: Option<String>,
    pub display_name: String,
    pub role: Option<String>,
    pub member_count: i64,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

/// A group member joined with the user's SCIM resource id and email.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct ScimGroupMemberRecord {
    pub group_id: Uuid,
    pub user_id: Uuid,
    pub scim_user_id: Uuid,
    pub user_name: String,
}

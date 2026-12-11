//! Identity wire views: users, orgs, members, projects, credentials.

use chrono::{DateTime, Utc};
use hyperion_db::models::identity::{Member, Org, OrgWithRole, User};
use hyperion_db::models::project::{ApiKey, EmbedKey, Project, Secret};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UserView {
    pub id: Uuid,
    pub email: String,
    pub name: String,
    pub is_instance_admin: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<User> for UserView {
    fn from(user: User) -> Self {
        Self {
            id: user.id,
            email: user.email,
            name: user.name,
            is_instance_admin: user.is_instance_admin,
            created_at: user.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgView {
    pub id: Uuid,
    pub slug: String,
    pub name: String,
    pub external_id: Option<String>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl From<Org> for OrgView {
    fn from(org: Org) -> Self {
        Self {
            id: org.id,
            slug: org.slug,
            name: org.name,
            external_id: org.external_id,
            created_at: org.created_at,
            updated_at: org.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct OrgRoleView {
    pub org: OrgView,
    pub role: String,
}

impl From<OrgWithRole> for OrgRoleView {
    fn from(org: OrgWithRole) -> Self {
        Self {
            org: OrgView {
                id: org.id,
                slug: org.slug,
                name: org.name,
                external_id: org.external_id,
                created_at: org.created_at,
                updated_at: org.updated_at,
            },
            role: org.role,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MeView {
    pub user: UserView,
    pub orgs: Vec<OrgRoleView>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MemberView {
    pub user_id: Uuid,
    pub email: String,
    pub name: String,
    pub role: String,
    /// SCIM suspended this membership; it no longer grants access.
    pub is_suspended: bool,
    /// The role comes from the identity provider's mapped groups, so an admin cannot set it.
    pub is_role_from_groups: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<Member> for MemberView {
    fn from(member: Member) -> Self {
        Self {
            user_id: member.user_id,
            email: member.email,
            name: member.name,
            role: member.role,
            is_suspended: member.is_suspended,
            is_role_from_groups: member.is_role_from_groups,
            created_at: member.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProjectView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub slug: String,
    pub name: String,
    pub external_id: Option<String>,
    pub settings: serde_json::Value,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl From<Project> for ProjectView {
    fn from(project: Project) -> Self {
        Self {
            id: project.id,
            org_id: project.org_id,
            slug: project.slug,
            name: project.name,
            external_id: project.external_id,
            settings: project.settings,
            created_at: project.created_at,
            updated_at: project.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Option<Uuid>,
    pub name: String,
    pub prefix: String,
    pub scopes: Vec<String>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub last_used_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub revoked_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<ApiKey> for ApiKeyView {
    fn from(key: ApiKey) -> Self {
        Self {
            id: key.id,
            org_id: key.org_id,
            project_id: key.project_id,
            name: key.name,
            prefix: key.prefix,
            scopes: key.scopes,
            last_used_at: key.last_used_at,
            revoked_at: key.revoked_at,
            created_at: key.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedKeyView {
    pub id: Uuid,
    pub org_id: Uuid,
    pub name: String,
    pub allowed_origins: Vec<String>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub revoked_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<EmbedKey> for EmbedKeyView {
    fn from(key: EmbedKey) -> Self {
        Self {
            id: key.id,
            org_id: key.org_id,
            name: key.name,
            allowed_origins: key.allowed_origins,
            revoked_at: key.revoked_at,
            created_at: key.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SecretView {
    pub name: String,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl From<Secret> for SecretView {
    fn from(secret: Secret) -> Self {
        Self {
            name: secret.name,
            created_at: secret.created_at,
            updated_at: secret.updated_at,
        }
    }
}

/// A new credential: the row a client may keep, and the secret it may not see again.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ApiKeyCreatedView {
    pub api_key: ApiKeyView,
    pub secret: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct EmbedKeyCreatedView {
    pub embed_key: EmbedKeyView,
    pub secret: String,
}

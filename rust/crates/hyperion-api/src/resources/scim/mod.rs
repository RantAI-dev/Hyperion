//! SCIM 2.0 provisioning (`/scim/v2`, RFC 7643 and RFC 7644) and the admin endpoints that manage
//! its per-org tokens and the role a group grants. The protocol routes speak SCIM's own list and
//! error shapes; the `/v1/.../scim/...` routes beside them follow `docs/conventions.md`.

mod admin;
mod auth;
mod discovery;
mod error;
mod filter;
mod groups;
mod json;
mod patch;
mod users;

use axum::Router;
use axum::routing::any;
use chrono::{DateTime, Utc};
use serde::Serialize;

use crate::resources::common;
use crate::state::AppState;

pub use auth::ScimAccess;
pub use error::{ScimError, ScimResult};
pub use json::{ScimBody, ScimJson, ScimQuery};

/// The core User schema.
pub const USER_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:User";
/// The core Group schema.
pub const GROUP_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:Group";
/// The ListResponse message schema.
pub const LIST_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:ListResponse";
/// The PatchOp message schema.
pub const PATCH_SCHEMA: &str = "urn:ietf:params:scim:api:messages:2.0:PatchOp";
/// The ServiceProviderConfig schema.
pub const SERVICE_PROVIDER_CONFIG_SCHEMA: &str =
    "urn:ietf:params:scim:schemas:core:2.0:ServiceProviderConfig";
/// The ResourceType schema.
pub const RESOURCE_TYPE_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:ResourceType";
/// The Schema schema.
pub const SCHEMA_SCHEMA: &str = "urn:ietf:params:scim:schemas:core:2.0:Schema";

/// A page holds at most this many resources, however large `count` is.
pub const MAX_RESULTS: i64 = 200;
/// The count when the caller sends none.
pub const DEFAULT_RESULTS: i64 = 100;
/// The prefix of a SCIM token, so it can never be confused with an API key.
pub const TOKEN_PREFIX: &str = "hyp_scim_";

const LIST_ROLES: [&str; 3] = ["admin", "member", "viewer"];

pub fn routes() -> Router<AppState> {
    Router::new()
        .merge(admin::routes())
        .merge(discovery::routes())
        .merge(users::routes())
        .merge(groups::routes())
        // Unknown paths under the SCIM base still answer with the RFC 7644 error body.
        .route("/scim/v2", any(unknown_path))
        .route("/scim/v2/{*rest}", any(unknown_path))
}

async fn unknown_path() -> ScimError {
    ScimError::unknown_path()
}

/// The method-not-allowed handler every SCIM method router falls back to.
pub async fn method_not_allowed() -> ScimError {
    ScimError::method_not_allowed()
}

/// What a SCIM list query carries. `sortBy`, `sortOrder` and the attribute projections are
/// accepted and ignored because the service provider advertises sort support as false.
#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ScimListQuery {
    #[serde(default)]
    pub filter: Option<String>,
    #[serde(default)]
    pub start_index: Option<i64>,
    #[serde(default)]
    pub count: Option<i64>,
    #[serde(default)]
    pub sort_by: Option<String>,
    #[serde(default)]
    pub sort_order: Option<String>,
    #[serde(default)]
    pub attributes: Option<String>,
    #[serde(default)]
    pub excluded_attributes: Option<String>,
}

/// A validated 1-based page request.
#[derive(Debug, Clone, Copy)]
pub struct ScimPage {
    pub offset: i64,
    pub limit: i64,
    pub start_index: i64,
}

#[must_use]
pub fn page(query: &ScimListQuery) -> ScimPage {
    // RFC 7644 §3.4.2.4: a startIndex below 1 is read as 1, and a negative count as 0.
    let start_index = query.start_index.unwrap_or(1).max(1);
    let limit = query.count.unwrap_or(DEFAULT_RESULTS).clamp(0, MAX_RESULTS);
    ScimPage {
        offset: start_index.saturating_sub(1),
        limit,
        start_index,
    }
}

/// A SCIM `ListResponse`, the one list shape `/scim/v2` uses instead of `{data, nextCursor}`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScimListResponse<T> {
    pub schemas: [&'static str; 1],
    pub total_results: i64,
    pub start_index: i64,
    pub items_per_page: i64,
    #[serde(rename = "Resources")]
    pub resources: Vec<T>,
}

#[must_use]
pub fn list_response<T>(
    total_results: i64,
    page: ScimPage,
    resources: Vec<T>,
) -> ScimListResponse<T> {
    ScimListResponse {
        schemas: [LIST_SCHEMA],
        total_results,
        start_index: page.start_index,
        items_per_page: i64::try_from(resources.len()).unwrap_or(i64::MAX),
        resources,
    }
}

/// The `meta` every resource carries. `version` is absent and no `ETag` is sent because
/// `ServiceProviderConfig` advertises `etag.supported: false`.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScimMeta {
    pub resource_type: &'static str,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub last_modified: DateTime<Utc>,
    pub location: String,
}

/// The base every location is built from; relative when the instance has no public URL.
#[must_use]
pub fn resource_base(state: &AppState) -> String {
    match state.config().public_url.as_deref() {
        Some(url) => format!("{}/scim/v2", url.trim_end_matches('/')),
        None => "/scim/v2".to_owned(),
    }
}

#[must_use]
pub fn resource_location(state: &AppState, collection: &str, id: &str) -> String {
    format!("{}/{collection}/{id}", resource_base(state))
}

/// The roles a group may grant, for the admin validation.
#[must_use]
pub fn is_list_role(role: &str) -> bool {
    LIST_ROLES.contains(&role)
}

/// Records one SCIM write. The resource is already committed, so an audit failure is logged rather
/// than reported as a failed write the IdP would retry.
pub async fn audit_write(
    state: &AppState,
    access: ScimAccess,
    action: &str,
    resource_type: &str,
    resource_id: &str,
    data: serde_json::Value,
) {
    let token_id = access.token_id.to_string();
    let result = common::audit_as(
        state,
        access.org_id,
        None,
        "scim_token",
        Some(&token_id),
        action,
        resource_type,
        Some(resource_id),
        &data,
    )
    .await;
    if let Err(error) = result {
        tracing::error!(error = ?error, action, "SCIM audit event could not be recorded");
    }
}

#[cfg(test)]
mod tests {
    use super::{ScimListQuery, page};

    #[test]
    fn clamps_the_one_based_page() {
        let query = ScimListQuery {
            start_index: Some(0),
            count: Some(1000),
            ..ScimListQuery::default()
        };
        let page = page(&query);
        assert_eq!(page.start_index, 1);
        assert_eq!(page.offset, 0);
        assert_eq!(page.limit, 200);
    }
}

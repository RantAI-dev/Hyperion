//! What a caller may reach. `/v1/orgs/{orgId}` needs membership of that org or an org-level key;
//! `/v1/projects/{id}` needs membership, an API key for that project or org, or an embed token for
//! it. An id the caller cannot reach is always `404`, so another tenant's ids look like ids that do
//! not exist.
//!
//! Embed tokens are denied by default: `ProjectAccess` rejects one unless the route declared the
//! embed view it serves with [`EmbedRoute`]. A route that forgets to declare is closed, not open.

use axum::extract::{FromRequestParts, RawPathParams};
use axum::http::request::Parts;
use hyperion_db::repo::{memberships, projects};
use uuid::Uuid;

use crate::auth::{Caller, CallerKind};
use crate::error::{ApiResult, AppError};
use crate::state::AppState;

/// The embed view a route serves, added to the request by that route's method router. Absent means
/// no embed token may use the route at all.
#[derive(Debug, Clone, Copy)]
pub struct EmbedRoute(pub &'static str);

/// The UUID under a named path parameter, whatever else the route carries.
async fn path_uuid<S: Send + Sync>(parts: &mut Parts, state: &S, name: &str) -> ApiResult<Uuid> {
    let params = RawPathParams::from_request_parts(parts, state)
        .await
        .map_err(|_| AppError::not_found())?;
    params
        .iter()
        .find_map(|(key, value)| (key == name).then(|| Uuid::parse_str(value).ok()).flatten())
        .ok_or_else(AppError::not_found)
}

/// How much of a resource a caller needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Need {
    Read,
    Write,
    Admin,
    /// A machine posting production scores: an `ingest` or `write` API key, or a member session.
    Ingest,
}

fn role_allows(role: &str, need: Need) -> bool {
    match need {
        Need::Read => true,
        Need::Write | Need::Ingest => matches!(role, "owner" | "admin" | "member"),
        Need::Admin => matches!(role, "owner" | "admin"),
    }
}

fn scope_allows(scopes: &[String], need: Need) -> bool {
    scopes.iter().any(|scope| match need {
        Need::Read => matches!(scope.as_str(), "read" | "admin"),
        Need::Write => matches!(scope.as_str(), "write" | "admin"),
        Need::Admin => scope == "admin",
        Need::Ingest => matches!(scope.as_str(), "ingest" | "write" | "admin"),
    })
}

fn check(caller: &Caller, role: Option<&str>, need: Need) -> ApiResult<()> {
    let allowed = match &caller.kind {
        CallerKind::User(_) => role.map(|role| role_allows(role, need)).unwrap_or(false),
        CallerKind::ApiKey(key) => scope_allows(&key.scopes, need),
        // An embed token only ever reads; the route checks the view it carries.
        CallerKind::Embed(_) => need == Need::Read,
    };
    if allowed {
        Ok(())
    } else {
        Err(AppError::forbidden().message("You do not have the role or scope this endpoint needs."))
    }
}

/// Records the tenant on the request's log span, so the one line per request carries it.
pub(crate) fn note_tenant(org_id: Uuid) {
    tracing::Span::current().record("tenant_id", tracing::field::display(org_id));
}

/// Records the signed-in person on the request's log span.
pub(crate) fn note_user(user_id: Uuid) {
    tracing::Span::current().record("user_id", tracing::field::display(user_id));
}

/// The caller's membership of one org.
#[derive(Debug, Clone)]
pub struct OrgAccess {
    pub org_id: Uuid,
    pub caller: Caller,
    /// The membership role; `None` for an API key.
    pub role: Option<String>,
}

impl OrgAccess {
    /// Rejects a caller without the needed role or scope.
    ///
    /// # Errors
    /// `403 permission_denied`.
    pub fn require(&self, need: Need) -> ApiResult<()> {
        check(&self.caller, self.role.as_deref(), need)
    }
}

impl FromRequestParts<AppState> for OrgAccess {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let caller = Caller::from_request_parts(parts, state).await?;
        let org_id = path_uuid(parts, state, "orgId").await?;
        let role = match &caller.kind {
            CallerKind::User(user) => {
                let mut tx = state.db().system().await?;
                let access = memberships::access_of(&mut tx, org_id, user.user_id).await?;
                tx.commit().await?;
                match access {
                    Some(access) if access.is_suspended => {
                        return Err(AppError::forbidden()
                            .message("Your access to this organisation is suspended."));
                    }
                    Some(access) => Some(access.role),
                    None => return Err(AppError::not_found()),
                }
            }
            CallerKind::ApiKey(key) => {
                if key.project_id.is_some() {
                    return Err(AppError::forbidden()
                        .message("A project key cannot reach an organisation-level endpoint."));
                }
                if key.org_id != org_id {
                    return Err(AppError::not_found());
                }
                None
            }
            // No org route serves an embed view; that is a property of the whole group, so it is
            // refused before the id is compared.
            CallerKind::Embed(_) => {
                return Err(AppError::forbidden()
                    .message("An embed token does not manage an organisation."));
            }
        };
        note_tenant(org_id);
        if let CallerKind::User(user) = &caller.kind {
            note_user(user.user_id);
        }
        Ok(Self {
            org_id,
            caller,
            role,
        })
    }
}

/// The caller's reach into one project, and the org that owns it.
#[derive(Debug, Clone)]
pub struct ProjectAccess {
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub caller: Caller,
    /// The membership role; `None` for an API key or embed token.
    pub role: Option<String>,
}

impl ProjectAccess {
    /// Rejects a caller without the needed role or scope.
    ///
    /// # Errors
    /// `403 permission_denied`.
    pub fn require(&self, need: Need) -> ApiResult<()> {
        check(&self.caller, self.role.as_deref(), need)
    }

    /// An embed token pinned to one target sees no other target.
    ///
    /// # Errors
    /// `404 not_found` when the route names another target.
    pub fn require_target(&self, target_id: Uuid) -> ApiResult<()> {
        match self.caller.embed_target() {
            Some(pinned) if pinned != target_id => Err(AppError::not_found()),
            _ => Ok(()),
        }
    }

    /// A mutation a session or API key may do with `need`, or an embed token may do when its
    /// `permissions` include `permission`. Anything else is `403 permission_denied`.
    ///
    /// # Errors
    /// `403 permission_denied`.
    pub fn require_or_embed(&self, need: Need, permission: &str) -> ApiResult<()> {
        match &self.caller.kind {
            CallerKind::Embed(embed) => {
                if embed
                    .permissions
                    .iter()
                    .any(|granted| granted == permission)
                {
                    Ok(())
                } else {
                    Err(AppError::forbidden().message(
                        "This embed token does not include the permission this endpoint needs.",
                    ))
                }
            }
            _ => self.require(need),
        }
    }

    /// The target key an embed token pins every target-scoped list to.
    ///
    /// # Errors
    /// A database failure.
    pub async fn pinned_target_key(
        &self,
        conn: &mut sqlx::PgConnection,
    ) -> ApiResult<Option<String>> {
        let Some(target_id) = self.pinned_target() else {
            return Ok(None);
        };
        let key = sqlx::query_scalar::<_, String>(
            "select key from targets where org_id = $1 and id = $2",
        )
        .bind(self.org_id)
        .bind(target_id)
        .fetch_optional(&mut *conn)
        .await?;
        Ok(key)
    }

    /// The target an embed token pins every target-scoped list to.
    #[must_use]
    pub fn pinned_target(&self) -> Option<Uuid> {
        self.caller.embed_target()
    }
}

impl FromRequestParts<AppState> for ProjectAccess {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        let caller = Caller::from_request_parts(parts, state).await?;
        let project_id = path_uuid(parts, state, "projectId").await?;

        match &caller.kind {
            CallerKind::User(user) => {
                let mut tx = state.db().system().await?;
                let memberships = memberships::for_user(&mut tx, user.user_id).await?;
                tx.commit().await?;
                for membership in memberships {
                    let mut tx = state.db().tenant(membership.org_id).await?;
                    let found = projects::get(&mut tx, membership.org_id, project_id).await?;
                    tx.commit().await?;
                    if found.is_some() {
                        if membership.is_suspended {
                            return Err(AppError::forbidden()
                                .message("Your access to this organisation is suspended."));
                        }
                        note_tenant(membership.org_id);
                        note_user(user.user_id);
                        return Ok(Self {
                            org_id: membership.org_id,
                            project_id,
                            caller,
                            role: Some(membership.role),
                        });
                    }
                }
                Err(AppError::not_found())
            }
            CallerKind::ApiKey(key) => {
                if key.project_id.is_some_and(|owned| owned != project_id) {
                    return Err(AppError::not_found());
                }
                let mut tx = state.db().tenant(key.org_id).await?;
                let found = projects::get(&mut tx, key.org_id, project_id).await?;
                tx.commit().await?;
                found.ok_or(AppError::not_found())?;
                note_tenant(key.org_id);
                Ok(Self {
                    org_id: key.org_id,
                    project_id,
                    caller,
                    role: None,
                })
            }
            CallerKind::Embed(embed) => {
                // Deny by default: only a route that declared its embed view may use a token.
                let view = parts
                    .extensions
                    .get::<EmbedRoute>()
                    .map(|route| route.0)
                    .ok_or_else(|| {
                        AppError::forbidden().message("No embed view is served on this endpoint.")
                    })?;
                if !embed.views.iter().any(|granted| granted == view) {
                    return Err(AppError::forbidden().message(
                        "This embed token does not include the view this endpoint serves.",
                    ));
                }
                if embed.project_id != project_id {
                    return Err(AppError::not_found());
                }
                let mut tx = state.db().tenant(embed.org_id).await?;
                let found = projects::get(&mut tx, embed.org_id, project_id).await?;
                tx.commit().await?;
                found.ok_or(AppError::not_found())?;
                note_tenant(embed.org_id);
                Ok(Self {
                    org_id: embed.org_id,
                    project_id,
                    caller,
                    role: None,
                })
            }
        }
    }
}

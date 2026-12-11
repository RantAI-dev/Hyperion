//! Who am I: the signed-in person and their organisations, which the web app loads first. The
//! key counterpart is `/v1/identity`, which answers with the API key's own project and scopes:
//! a program client (the SDKs, the MCP server) has no person to ask.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::get;
use hyperion_db::repo::{orgs, users};
use uuid::Uuid;

use crate::auth::Caller;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;
use crate::views::identity::{MeView, OrgRoleView, UserView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/me", get(me))
        .route("/v1/identity", get(identity))
}

async fn me(State(state): State<AppState>, caller: Caller) -> ApiResult<Json<MeView>> {
    let session = caller.require_user()?;
    let mut tx = state.db().system().await?;
    let user = users::by_id(&mut tx, session.user_id)
        .await?
        .ok_or_else(AppError::unauthenticated)?;
    let orgs = orgs::list_for_user(&mut tx, session.user_id).await?;
    tx.commit().await?;
    Ok(Json(MeView {
        user: UserView::from(user),
        orgs: orgs.into_iter().map(OrgRoleView::from).collect(),
    }))
}

#[derive(Debug, serde::Serialize)]
#[serde(rename_all = "camelCase")]
struct IdentityView {
    org_id: Uuid,
    /// The project the key is pinned to; `null` for an org-level key.
    project_id: Option<Uuid>,
    scopes: Vec<String>,
}

async fn identity(caller: Caller) -> ApiResult<Json<IdentityView>> {
    let key = caller
        .api_key()
        .ok_or_else(|| AppError::forbidden().message("This endpoint needs an API key."))?;
    Ok(Json(IdentityView {
        org_id: key.org_id,
        project_id: key.project_id,
        scopes: key.scopes.clone(),
    }))
}

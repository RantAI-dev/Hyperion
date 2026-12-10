//! Who am I: the signed-in person and their organisations, which the web app loads first.

use axum::Json;
use axum::Router;
use axum::extract::State;
use axum::routing::get;
use hyperion_db::repo::{orgs, users};

use crate::auth::Caller;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;
use crate::views::identity::{MeView, OrgRoleView, UserView};

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/me", get(me))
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

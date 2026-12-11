//! End users: who a project's conversations belonged to, with their volume, cost, feedback and
//! quality in a window, and the sessions they took part in.
use axum::extract::State;
use axum::routing::get;
use axum::{Extension, Json, Router};
use chrono::{DateTime, TimeDelta, Utc};
use hyperion_db::PageRequest;
use hyperion_db::repo::{end_users, traces};

use crate::access::{EmbedRoute, Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{List, PaginationQuery, PathParams, QueryParams};
use crate::resources::common::Validation;
use crate::state::AppState;
use crate::views::trace::SessionView;
use crate::views::user::{UserDetailView, UserView, empty_user};

/// The most sessions one user's detail returns.
const RECENT_SESSIONS: i64 = 20;
/// The default window, and the widest one, in days.
const DEFAULT_WINDOW_DAYS: i64 = 30;
const MAX_WINDOW_DAYS: i64 = 90;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/users",
            get(list_users).layer(Extension(EmbedRoute("trace"))),
        )
        .route(
            "/v1/projects/{projectId}/users/{externalUserId}",
            get(get_user).layer(Extension(EmbedRoute("trace"))),
        )
}

#[derive(Debug, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UserPath {
    external_user_id: String,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct WindowQuery {
    #[serde(default)]
    from: Option<DateTime<Utc>>,
    #[serde(default)]
    to: Option<DateTime<Utc>>,
}

#[derive(Debug, Default, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct UsersQuery {
    #[serde(default)]
    from: Option<DateTime<Utc>>,
    #[serde(default)]
    to: Option<DateTime<Utc>>,
    #[serde(default)]
    q: Option<String>,
    #[serde(default)]
    sort: Option<String>,
}

async fn list_users(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
    QueryParams(query): QueryParams<UsersQuery>,
) -> ApiResult<Json<List<UserView>>> {
    access.require(Need::Read)?;
    let request = PageRequest::clamped(page.limit, None)?;
    let (from, to) = window(query.from, query.to)?;
    let prefix = prefix(query.q.as_deref())?;
    let sort = sort(query.sort.as_deref())?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let pinned = access.pinned_target_key(&mut tx).await?;
    let (rows, next_cursor) = end_users::list(
        &mut tx,
        access.org_id,
        access.project_id,
        &end_users::UserFilters {
            from,
            to,
            from_param: query.from,
            to_param: query.to,
            prefix: prefix.as_deref(),
            target_key: pinned.as_deref(),
            sort,
        },
        i64::from(request.limit),
        page.cursor.as_deref(),
    )
    .await?;
    tx.commit().await?;
    Ok(Json(List {
        data: rows.into_iter().map(UserView::from).collect(),
        next_cursor,
    }))
}

async fn get_user(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<UserPath>,
    QueryParams(query): QueryParams<WindowQuery>,
) -> ApiResult<Json<UserDetailView>> {
    access.require(Need::Read)?;
    let (from, to) = window(query.from, query.to)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let pinned = access.pinned_target_key(&mut tx).await?;
    let user = end_users::get(
        &mut tx,
        access.org_id,
        access.project_id,
        &path.external_user_id,
        from,
        to,
        pinned.as_deref(),
    )
    .await?;
    let user = match user {
        Some(user) => UserView::from(user),
        None => {
            if end_users::exists(
                &mut tx,
                access.org_id,
                access.project_id,
                &path.external_user_id,
                pinned.as_deref(),
            )
            .await?
            {
                empty_user(&path.external_user_id)
            } else {
                return Err(AppError::not_found());
            }
        }
    };
    let sessions = traces::sessions_for_user(
        &mut tx,
        access.org_id,
        access.project_id,
        &traces::UserSessionFilters {
            external_user_id: &path.external_user_id,
            from,
            to,
            target_key: pinned.as_deref(),
        },
        RECENT_SESSIONS,
    )
    .await?;
    tx.commit().await?;
    Ok(Json(UserDetailView {
        user,
        recent_sessions: sessions.into_iter().map(SessionView::from).collect(),
    }))
}

/// The requested window, defaulting to the last 30 days. A window wider than 90 days, or one that
/// ends before it starts, is a field error on `from`.
fn window(
    from: Option<DateTime<Utc>>,
    to: Option<DateTime<Utc>>,
) -> ApiResult<(DateTime<Utc>, DateTime<Utc>)> {
    let to = to.unwrap_or_else(Utc::now);
    let default_from = to - TimeDelta::try_days(DEFAULT_WINDOW_DAYS).unwrap_or_default();
    let from = from.unwrap_or(default_from);
    let mut check = Validation::new();
    if from > to {
        check.push("from", "Use a time at or before to.");
    } else if to - from > TimeDelta::try_days(MAX_WINDOW_DAYS).unwrap_or_default() {
        check.push("from", "Use a window of at most 90 days.");
    }
    check.finish()?;
    Ok((from, to))
}

/// A prefix of the external id, matched from the start; never a pattern.
fn prefix(q: Option<&str>) -> ApiResult<Option<String>> {
    let Some(q) = q else { return Ok(None) };
    if q.chars().count() > 200 {
        return Err(AppError::field("q", "Use at most 200 characters."));
    }
    Ok(Some(q.to_owned()))
}

fn sort(raw: Option<&str>) -> ApiResult<end_users::UserSort> {
    let raw = raw.unwrap_or("last_seen");
    end_users::UserSort::parse(raw)
        .ok_or_else(|| AppError::field("sort", "Use last_seen, cost, traces or negative_feedback."))
}

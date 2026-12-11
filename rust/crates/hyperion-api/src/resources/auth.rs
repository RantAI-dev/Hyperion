//! Sign-up, sign-in and sign-out. Passwords are Argon2id; the session is one opaque cookie.

use axum::extract::State;
use axum::http::header::{SET_COOKIE, USER_AGENT};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::post;
use axum::{Json, Router};
use hyperion_db::models::identity::User;
use hyperion_db::repo::{memberships, orgs, sessions, users};
use serde::{Deserialize, Serialize};

use crate::auth::{Caller, password, session};
use crate::client_ip::ClientIp;
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::JsonBody;
use crate::resources::common::{self, Validation, slugify, unique_org_slug};
use crate::state::AppState;
use crate::views::identity::{OrgView, UserView};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/v1/auth/signup", post(signup))
        .route("/v1/auth/login", post(login))
        .route("/v1/auth/logout", post(logout))
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct SignupRequest {
    email: String,
    name: String,
    password: String,
    org_name: String,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct LoginRequest {
    email: String,
    password: String,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct SignupResponse {
    user: UserView,
    org: OrgView,
}

#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
struct LoginResponse {
    user: UserView,
}

const MAX_EMAIL_CHARS: usize = 320;
const MAX_NAME_CHARS: usize = 200;

async fn signup(
    State(state): State<AppState>,
    headers: HeaderMap,
    JsonBody(request): JsonBody<SignupRequest>,
) -> ApiResult<Response> {
    let email = request.email.trim().to_owned();
    let name = request.name.trim().to_owned();
    let org_name = request.org_name.trim().to_owned();
    let mut check = Validation::new();
    if !is_email(&email) {
        check.push("/email", "Use a valid email address.");
    }
    check.name("/name", &name, MAX_NAME_CHARS);
    check.name("/orgName", &org_name, MAX_NAME_CHARS);
    let password_chars = request.password.chars().count();
    if !(password::MIN_PASSWORD_CHARS..=password::MAX_PASSWORD_CHARS).contains(&password_chars) {
        check.push(
            "/password",
            &format!(
                "Use between {} and {} characters.",
                password::MIN_PASSWORD_CHARS,
                password::MAX_PASSWORD_CHARS
            ),
        );
    }
    check.finish()?;

    let hash = password::hash(&request.password).map_err(|error| {
        tracing::error!(error = %error, "password hash failed");
        AppError::internal()
    })?;

    let mut tx = state.db().system().await?;
    let existing_users = users::count(&mut tx).await?;
    if existing_users > 0 && !state.config().open_signup {
        return Err(AppError::forbidden().message(
            "This instance is closed to sign-ups. Ask an administrator for an invitation.",
        ));
    }
    let user = users::create(&mut tx, &email, &name, &hash).await?;
    let user = if existing_users == 0 {
        users::set_instance_admin(&mut tx, user.id, true).await?
    } else {
        user
    };
    let slug = unique_org_slug(&mut tx, &slugify(&org_name)).await?;
    let org = orgs::create(&mut tx, &slug, &org_name, None).await?;
    memberships::add(&mut tx, org.id, user.id, memberships::OWNER).await?;
    tx.commit().await?;

    let caller_id = user.id.to_string();
    if let Err(error) = common::audit_as(
        &state,
        org.id,
        None,
        "user",
        Some(&caller_id),
        "user.signed_up",
        "user",
        Some(&caller_id),
        &serde_json::json!({"email": user.email}),
    )
    .await
    {
        tracing::warn!(error = ?error, "audit event for signup failed");
    }

    let (token, _) = crate::auth::start_session(&state, user.id, user_agent(&headers)).await?;
    let body = SignupResponse {
        user: UserView::from(user),
        org: OrgView::from(org),
    };
    Ok(with_cookie(
        (StatusCode::CREATED, Json(body)).into_response(),
        session::set_cookie(&token, state.config().cookie_secure),
    ))
}

async fn login(
    State(state): State<AppState>,
    client: ClientIp,
    headers: HeaderMap,
    JsonBody(request): JsonBody<LoginRequest>,
) -> ApiResult<Response> {
    let email = request.email.trim().to_owned();
    let client = client.0.map(|ip| ip.to_string());
    let wait = state
        .logins()
        .blocked_for(&email)
        .into_iter()
        .chain(
            client
                .as_deref()
                .and_then(|key| state.logins().blocked_for_client(key)),
        )
        .max();
    if let Some(seconds) = wait {
        return Err(AppError::new(crate::error_codes::ErrorCode::RateLimited)
            .message("Too many failed sign-ins. Try again later.")
            .retry_after(seconds));
    }

    let mut tx = state.db().system().await?;
    let user = users::by_email(&mut tx, &email).await?;
    tx.commit().await?;

    let verified = match &user {
        Some(row) => match row.password_hash.as_deref() {
            Some(stored) => password::verify(&request.password, stored),
            None => {
                password::verify_nothing(&request.password);
                false
            }
        },
        None => {
            // Same work as a real check, so a missing account does not answer faster.
            password::verify_nothing(&request.password);
            false
        }
    };

    if !verified {
        state.logins().record_failure(&email);
        if let Some(key) = client.as_deref() {
            state.logins().record_client_failure(key);
        }
        if let Some(row) = &user
            && state.logins().blocked_for(&email).is_some()
        {
            record_failure_burst(&state, row).await;
        }
        return Err(AppError::unauthenticated().message("The email or password is not correct."));
    }
    let user = user.ok_or_else(AppError::unauthenticated)?;
    state.logins().clear(&email);
    require_password_login(&state, &user).await?;

    let (token, _) = crate::auth::start_session(&state, user.id, user_agent(&headers)).await?;
    let body = LoginResponse {
        user: UserView::from(user),
    };
    Ok(with_cookie(
        (StatusCode::OK, Json(body)).into_response(),
        session::set_cookie(&token, state.config().cookie_secure),
    ))
}

async fn logout(State(state): State<AppState>, caller: Caller) -> ApiResult<Response> {
    let user = caller.require_user()?;
    let mut tx = state.db().system().await?;
    sessions::delete(&mut tx, user.session_id).await?;
    tx.commit().await?;
    let mut response = StatusCode::NO_CONTENT.into_response();
    response.headers_mut().insert(
        SET_COOKIE,
        session::clear_cookie(state.config().cookie_secure),
    );
    Ok(response)
}

fn with_cookie(mut response: Response, cookie: HeaderValue) -> Response {
    response.headers_mut().insert(SET_COOKIE, cookie);
    response
}

/// A member whose only org requires SSO cannot sign in with a password. An owner keeps it as the
/// break glass for an identity provider that is down; existing sessions are not touched.
async fn require_password_login(state: &AppState, user: &User) -> ApiResult<()> {
    let rows = {
        let mut tx = state.db().system().await?;
        let rows = orgs::list_for_user(&mut tx, user.id).await?;
        tx.commit().await?;
        rows
    };
    let [only] = rows.as_slice() else {
        return Ok(());
    };
    if only.role == memberships::OWNER {
        return Ok(());
    }
    if crate::auth::sso::requires_sso(state, only.id).await? {
        return Err(AppError::new(ErrorCode::SsoRequired).message(
            "This organisation requires SSO sign-in. Continue with your identity provider; an owner can still use a password.",
        ));
    }
    Ok(())
}

fn user_agent(headers: &HeaderMap) -> &str {
    headers
        .get(USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}

fn is_email(email: &str) -> bool {
    let Some((local, domain)) = email.split_once('@') else {
        return false;
    };
    !local.is_empty()
        && !domain.is_empty()
        && !email.contains(char::is_whitespace)
        && email.chars().count() <= MAX_EMAIL_CHARS
        && domain.contains('.')
}

/// One audit event when the failures for an email reach the limit. It never changes the response.
async fn record_failure_burst(state: &AppState, user: &User) {
    let orgs = match state.db().system().await {
        Ok(mut tx) => {
            let orgs = orgs::list_for_user(&mut tx, user.id)
                .await
                .unwrap_or_default();
            let _ = tx.commit().await;
            orgs
        }
        Err(error) => {
            tracing::warn!(error = ?error, "could not open a transaction for the audit event");
            return;
        }
    };
    let Some(first) = orgs.first() else {
        return;
    };
    if let Err(error) = common::audit_as(
        state,
        first.id,
        None,
        "user",
        Some(&user.id.to_string()),
        "auth.login_failed",
        "user",
        Some(&user.id.to_string()),
        &serde_json::json!({"reason": "too many failures"}),
    )
    .await
    {
        tracing::warn!(error = ?error, "audit event for a failed sign-in burst failed");
    }
}

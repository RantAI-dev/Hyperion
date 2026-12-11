//! OpenID Connect sign-in: the org's connection, the public start and callback routes, and the
//! methods the sign-in page asks about. The client secret is written here and never read back.

use axum::extract::State;
use axum::http::header::{LOCATION, SET_COOKIE, USER_AGENT};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::get;
use axum::{Json, Router};
use chrono::{DateTime, Utc};
use hyperion_db::models::identity::SsoConnection;
use hyperion_db::repo::{orgs, sso};
use serde::{Deserialize, Serialize};

use crate::access::{Need, OrgAccess};
use crate::auth::oidc::{self, OidcError};
use crate::auth::{session, sso as flow};
use crate::error::{ApiResult, AppError};
use crate::error_codes::ErrorCode;
use crate::extract::{JsonBody, PathParams, QueryParams};
use crate::resources::common::{self, Validation};
use crate::state::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/orgs/{orgId}/sso",
            get(get_connection)
                .put(put_connection)
                .delete(delete_connection),
        )
        .route("/v1/auth/sso/{orgSlug}/start", get(start))
        .route("/v1/auth/sso/callback", get(callback))
        .route("/v1/auth/methods", get(methods))
}

/// The connection as the admin screen sees it: never the client secret.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SsoConnectionView {
    pub issuer: String,
    pub client_id: String,
    pub default_role: String,
    pub is_required: bool,
    pub is_enabled: bool,
    /// The callback to register at the identity provider; `null` without `HYPERION_PUBLIC_URL`.
    pub redirect_uri: Option<String>,
    /// The link to share with this org's people.
    pub sign_in_url: String,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct PutConnectionRequest {
    issuer: String,
    client_id: String,
    #[serde(default)]
    client_secret: Option<String>,
    default_role: String,
    is_required: bool,
    is_enabled: bool,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct StartQuery {
    #[serde(default)]
    return_to: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct MethodsQuery {
    #[serde(default)]
    org: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct OrgSlugPath {
    org_slug: String,
}

/// What the sign-in page needs to choose between a password form and an SSO button.
#[derive(Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AuthMethodsView {
    pub password: bool,
    pub sso: bool,
}

const ROLES: [&str; 2] = ["member", "viewer"];
const MAX_ISSUER_CHARS: usize = 2048;
const MAX_CLIENT_ID_CHARS: usize = 256;
const MAX_SECRET_CHARS: usize = 4096;

async fn get_connection(
    State(state): State<AppState>,
    access: OrgAccess,
) -> ApiResult<Json<SsoConnectionView>> {
    admin(&access)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let connection = sso::connection(&mut tx, access.org_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    let org = orgs::by_id(&mut tx, access.org_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    tx.commit().await?;
    Ok(Json(view(&state, &org.slug, &connection)))
}

async fn put_connection(
    State(state): State<AppState>,
    access: OrgAccess,
    JsonBody(request): JsonBody<PutConnectionRequest>,
) -> ApiResult<(StatusCode, Json<SsoConnectionView>)> {
    admin(&access)?;
    let issuer = request.issuer.trim().to_owned();
    let client_id = request.client_id.trim().to_owned();
    let mut check = Validation::new();
    if !is_http_url(&issuer) || issuer.chars().count() > MAX_ISSUER_CHARS {
        check.push(
            "/issuer",
            "Use the identity provider's issuer URL, starting with https:// or http://.",
        );
    }
    check.name("/clientId", &client_id, MAX_CLIENT_ID_CHARS);
    check.one_of("/defaultRole", &request.default_role, &ROLES);
    if let Some(secret) = &request.client_secret
        && (secret.is_empty() || secret.chars().count() > MAX_SECRET_CHARS)
    {
        check.push(
            "/clientSecret",
            &format!("Use a secret of 1 to {MAX_SECRET_CHARS} characters."),
        );
    }
    check.finish()?;
    if flow::redirect_uri(&state).is_none() {
        return Err(AppError::new(ErrorCode::Unavailable).message(
            "Set HYPERION_PUBLIC_URL to the address people reach this instance at before saving an SSO connection.",
        ));
    }

    let policy = flow::egress(&state);
    if let Err(error) = oidc::discover(&policy, &issuer).await {
        tracing::warn!(error = %error, issuer = %issuer, "SSO discovery failed while saving a connection");
        return Err(match error {
            OidcError::IssuerMismatch => AppError::field(
                "/issuer",
                "The discovery document names a different issuer than the one you entered.",
            ),
            OidcError::NoClientAuth => AppError::field(
                "/issuer",
                "The identity provider offers neither client_secret_basic nor client_secret_post.",
            ),
            _ => AppError::field("/issuer", "The discovery document could not be read."),
        });
    }

    let mut tx = state.db().tenant(access.org_id).await?;
    let existing = sso::connection(&mut tx, access.org_id).await?;
    let Some(client_secret_ciphertext) = secret_ciphertext(&state, &request, existing.as_ref())?
    else {
        return Err(AppError::field(
            "/clientSecret",
            "This field is required when the connection is created.",
        ));
    };
    let connection = sso::upsert_connection(
        &mut tx,
        &sso::ConnectionInput {
            org_id: access.org_id,
            issuer: &issuer,
            client_id: &client_id,
            client_secret_ciphertext: &client_secret_ciphertext,
            default_role: &request.default_role,
            is_required: request.is_required,
            is_enabled: request.is_enabled,
        },
    )
    .await?;
    if let Some(previous) = &existing
        && previous.issuer != connection.issuer
    {
        // A subject is unique only inside its issuer; identities from another issuer would be
        // guesses that this provider happens to use the same subject string.
        sso::delete_identities(&mut tx, connection.id).await?;
    }
    let org = orgs::by_id(&mut tx, access.org_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    tx.commit().await?;

    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "sso.updated",
        "sso_connection",
        Some(&connection.id.to_string()),
        &serde_json::json!({
            "issuer": connection.issuer,
            "clientId": connection.client_id,
            "defaultRole": connection.default_role,
            "isRequired": connection.is_required,
            "isEnabled": connection.is_enabled,
            "isSecretChanged": request.client_secret.is_some(),
        }),
    )
    .await?;
    let status = common::created_status(existing.is_none());
    Ok((status, Json(view(&state, &org.slug, &connection))))
}

async fn delete_connection(
    State(state): State<AppState>,
    access: OrgAccess,
) -> ApiResult<StatusCode> {
    admin(&access)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let connection = sso::connection(&mut tx, access.org_id)
        .await?
        .ok_or_else(AppError::not_found)?;
    sso::delete_connection(&mut tx, access.org_id).await?;
    tx.commit().await?;
    common::audit(
        &state,
        access.org_id,
        None,
        &access.caller,
        "sso.deleted",
        "sso_connection",
        Some(&connection.id.to_string()),
        &serde_json::json!({"issuer": connection.issuer}),
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn start(
    State(state): State<AppState>,
    PathParams(path): PathParams<OrgSlugPath>,
    QueryParams(query): QueryParams<StartQuery>,
) -> ApiResult<Response> {
    let started = flow::start(&state, &path.org_slug, query.return_to.as_deref()).await?;
    let mut response = redirect(&started.location);
    response.headers_mut().append(
        SET_COOKIE,
        flow::state_cookie(&started.state_token, state.config().cookie_secure),
    );
    Ok(response)
}

async fn callback(
    State(state): State<AppState>,
    QueryParams(query): QueryParams<flow::CallbackQuery>,
    headers: HeaderMap,
) -> Response {
    let secure = state.config().cookie_secure;
    let browser_state = session::cookie_value(&headers, flow::STATE_COOKIE);
    let mut response =
        match flow::complete(&state, &query, browser_state, user_agent(&headers)).await {
            flow::CallbackOutcome::SignedIn {
                return_to,
                session_token,
            } => {
                let mut response = redirect(&return_to);
                response
                    .headers_mut()
                    .append(SET_COOKIE, session::set_cookie(&session_token, secure));
                response
            }
            flow::CallbackOutcome::Failed { code } => {
                redirect(&format!("/login?ssoError={}", code.as_str()))
            }
        };
    response
        .headers_mut()
        .append(SET_COOKIE, flow::clear_state_cookie(secure));
    response
}

async fn methods(
    State(state): State<AppState>,
    QueryParams(query): QueryParams<MethodsQuery>,
) -> ApiResult<Json<AuthMethodsView>> {
    let Some(slug) = query
        .org
        .as_deref()
        .map(str::trim)
        .filter(|slug| !slug.is_empty())
    else {
        return Err(AppError::field("org", "Name the organisation's slug."));
    };
    let mut tx = state.db().system().await?;
    let org = orgs::by_slug(&mut tx, slug).await?;
    tx.commit().await?;
    let Some(org) = org else {
        // An unknown slug looks like one with no SSO: the page does not learn which orgs exist.
        return Ok(Json(AuthMethodsView {
            password: true,
            sso: false,
        }));
    };
    let mut tx = state.db().tenant(org.id).await?;
    let connection = sso::connection(&mut tx, org.id).await?;
    tx.commit().await?;
    let sso = connection
        .as_ref()
        .is_some_and(|connection| connection.is_enabled);
    let is_required = connection
        .as_ref()
        .is_some_and(|connection| connection.is_required);
    Ok(Json(AuthMethodsView {
        password: !(sso && is_required),
        sso,
    }))
}

/// Writes and changes need a person who owns or administers the org; an API key is not one.
fn admin(access: &OrgAccess) -> ApiResult<()> {
    access.caller.require_user()?;
    access.require(Need::Admin)
}

fn view(state: &AppState, org_slug: &str, connection: &SsoConnection) -> SsoConnectionView {
    SsoConnectionView {
        issuer: connection.issuer.clone(),
        client_id: connection.client_id.clone(),
        default_role: connection.default_role.clone(),
        is_required: connection.is_required,
        is_enabled: connection.is_enabled,
        redirect_uri: flow::redirect_uri(state),
        sign_in_url: flow::sign_in_url(state, org_slug),
        created_at: connection.created_at,
        updated_at: connection.updated_at,
    }
}

/// The ciphertext to store: the new secret, or the one already there when the field is omitted.
fn secret_ciphertext(
    state: &AppState,
    request: &PutConnectionRequest,
    existing: Option<&SsoConnection>,
) -> ApiResult<Option<Vec<u8>>> {
    match &request.client_secret {
        Some(secret) => state
            .cipher()
            .encrypt(secret.as_bytes())
            .map(Some)
            .map_err(|error| {
                tracing::error!(error = %error, "the SSO client secret could not be encrypted");
                AppError::internal()
            }),
        None => Ok(existing.map(|connection| connection.client_secret_ciphertext.clone())),
    }
}

fn is_http_url(value: &str) -> bool {
    (value.starts_with("https://") || value.starts_with("http://"))
        && !value.contains(char::is_whitespace)
        && value.len() > "https://".len()
}

fn redirect(location: &str) -> Response {
    match HeaderValue::from_str(location) {
        Ok(value) => {
            let mut response = StatusCode::FOUND.into_response();
            response.headers_mut().insert(LOCATION, value);
            response
        }
        Err(_) => AppError::internal().into_response(),
    }
}

fn user_agent(headers: &HeaderMap) -> &str {
    headers
        .get(USER_AGENT)
        .and_then(|value| value.to_str().ok())
        .unwrap_or("")
}

//! OpenID Connect sign-in: start a flow, store it, and turn a callback into an ordinary session.
//!
//! The account a sign-in resolves to is never chosen by the identity provider beyond its `sub`:
//! an existing link wins, then an existing user who is already a member of this org, then a new
//! user with a membership. An email that belongs to someone outside the org is refused and never
//! linked, so a provider cannot be used to take over an account.

use axum::http::HeaderValue;
use chrono::{TimeDelta, Utc};
use hyperion_db::DbError;
use hyperion_db::models::identity::SsoConnection;
use hyperion_db::repo::{memberships, orgs as org_repo, sso, users};
use hyperion_providers::EgressPolicy;
use serde::Deserialize;
use uuid::Uuid;

use crate::error_codes::ErrorCode;
use crate::state::AppState;

use super::oidc::{self, ExchangeInput, IdTokenClaims, TokenInput};

/// How long a flow may wait for the person at the identity provider.
pub const ATTEMPT_MINUTES: i64 = 10;
/// The cookie that ties a flow's `state` to the browser that started it, so a callback URL
/// someone else started cannot sign this browser in to their account (login CSRF).
pub const STATE_COOKIE: &str = "hyperion_sso_state";
/// The scopes every sign-in asks for.
const SCOPES: &str = "openid email profile";
/// The longest return path accepted, in bytes.
const MAX_RETURN_TO: usize = 2048;

/// The query the identity provider sends back. The field names are the protocol's, not this
/// API's: an OAuth callback carries `error_description` with an underscore.
#[derive(Debug, Deserialize)]
pub struct CallbackQuery {
    #[serde(default)]
    pub code: Option<String>,
    #[serde(default)]
    pub state: Option<String>,
    #[serde(default)]
    pub error: Option<String>,
    #[serde(default)]
    pub error_description: Option<String>,
}

/// What the callback ends with: an ordinary session, or a registry code for `/login`.
#[derive(Debug)]
pub enum CallbackOutcome {
    SignedIn {
        return_to: String,
        session_token: String,
    },
    Failed {
        code: ErrorCode,
    },
}

/// A started flow: where to send the browser, and the `state` its cookie must hold.
#[derive(Debug)]
pub struct Started {
    pub location: String,
    pub state_token: String,
}

/// `Set-Cookie` holding a flow's `state` for the callback. `Lax` still sends it on the provider's
/// top-level redirect back.
#[must_use]
pub fn state_cookie(state_token: &str, secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    let text = format!(
        "{STATE_COOKIE}={state_token}; Path=/v1/auth/sso; HttpOnly; SameSite=Lax; Max-Age={}{secure}",
        ATTEMPT_MINUTES * 60
    );
    HeaderValue::from_str(&text).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// `Set-Cookie` that removes the flow cookie once its callback has run.
#[must_use]
pub fn clear_state_cookie(secure: bool) -> HeaderValue {
    let secure = if secure { "; Secure" } else { "" };
    let text =
        format!("{STATE_COOKIE}=; Path=/v1/auth/sso; HttpOnly; SameSite=Lax; Max-Age=0{secure}");
    HeaderValue::from_str(&text).unwrap_or_else(|_| HeaderValue::from_static(""))
}

/// The callback URL to register at the identity provider.
#[must_use]
pub fn redirect_uri(state: &AppState) -> Option<String> {
    state
        .config()
        .public_url
        .as_deref()
        .map(|base| format!("{}/v1/auth/sso/callback", base.trim_end_matches('/')))
}

/// The link an org admin shares: absolute when the public URL is configured.
#[must_use]
pub fn sign_in_url(state: &AppState, org_slug: &str) -> String {
    match state.config().public_url.as_deref() {
        Some(base) => format!(
            "{}/v1/auth/sso/{org_slug}/start",
            base.trim_end_matches('/')
        ),
        None => format!("/v1/auth/sso/{org_slug}/start"),
    }
}

/// A same-origin path, or `/`. Anything that could leave this origin — a scheme, `//host`, a
/// backslash a browser reads as a slash — is replaced by the home page.
#[must_use]
pub fn safe_return_to(raw: Option<&str>) -> String {
    let Some(text) = raw.map(str::trim) else {
        return "/".to_owned();
    };
    let safe = text.starts_with('/')
        && !text.starts_with("//")
        && !text.contains('\\')
        && !text.chars().any(char::is_control)
        && text.len() <= MAX_RETURN_TO;
    if safe {
        text.to_owned()
    } else {
        "/".to_owned()
    }
}

/// The egress rules every call to an identity provider follows, shared with agents and judges.
#[must_use]
pub fn egress(state: &AppState) -> EgressPolicy {
    EgressPolicy {
        allow_private_networks: state.config().allow_private_networks,
        ..EgressPolicy::default()
    }
}

/// Builds the authorization request and stores the flow behind it.
///
/// # Errors
/// `404 not_found` for an org with no enabled connection; `502 upstream_failed` when discovery
/// fails; `503 unavailable` when `HYPERION_PUBLIC_URL` is not set.
pub async fn start(
    state: &AppState,
    org_slug: &str,
    return_to: Option<&str>,
) -> crate::error::ApiResult<Started> {
    let org = {
        let mut tx = state.db().system().await?;
        let org = org_repo::by_slug(&mut tx, org_slug).await?;
        tx.commit().await?;
        org.ok_or_else(crate::error::AppError::not_found)?
    };
    let connection = enabled_connection(state, org.id).await?;
    let Some(redirect_uri) = redirect_uri(state) else {
        return Err(crate::error::AppError::new(ErrorCode::Unavailable).message(
            "SSO needs HYPERION_PUBLIC_URL so the identity provider can send people back.",
        ));
    };

    let policy = egress(state);
    let discovery = oidc::discover(&policy, &connection.issuer)
        .await
        .map_err(|error| {
            tracing::warn!(error = %error, "SSO discovery failed at sign-in start");
            crate::error::AppError::new(ErrorCode::UpstreamFailed)
        })?;
    if oidc::client_auth(&discovery).is_none() {
        tracing::warn!(issuer = %connection.issuer, "SSO issuer has no client secret method");
        return Err(crate::error::AppError::new(ErrorCode::UpstreamFailed));
    }

    let state_token = oidc::random_token(32);
    let verifier = oidc::random_token(32);
    let nonce = oidc::random_token(32);
    let return_to = safe_return_to(return_to);
    let state_hash = crate::crypto::sha256_hex(state_token.as_bytes());

    let mut tx = state.db().tenant(org.id).await?;
    sso::delete_expired_attempts(&mut tx, org.id).await?;
    sso::create_attempt(
        &mut tx,
        &sso::AttemptInput {
            org_id: org.id,
            connection_id: connection.id,
            state_hash: &state_hash,
            code_verifier: &verifier,
            nonce: &nonce,
            return_to: &return_to,
            expires_at: Utc::now() + TimeDelta::minutes(ATTEMPT_MINUTES),
        },
    )
    .await?;
    tx.commit().await?;

    let location = authorize_url(
        &discovery.authorization_endpoint,
        &connection.client_id,
        &redirect_uri,
        &state_token,
        &nonce,
        &oidc::code_challenge(&verifier),
    );
    Ok(Started {
        location,
        state_token,
    })
}

/// The org's connection when it exists and is enabled.
///
/// # Errors
/// `404 not_found` when there is none; a database failure otherwise.
async fn enabled_connection(
    state: &AppState,
    org_id: Uuid,
) -> crate::error::ApiResult<SsoConnection> {
    let mut tx = state.db().tenant(org_id).await?;
    let connection = sso::connection(&mut tx, org_id).await?;
    tx.commit().await?;
    connection
        .filter(|connection| connection.is_enabled)
        .ok_or_else(crate::error::AppError::not_found)
}

fn authorize_url(
    endpoint: &str,
    client_id: &str,
    redirect_uri: &str,
    state_token: &str,
    nonce: &str,
    challenge: &str,
) -> String {
    let separator = if endpoint.contains('?') { '&' } else { '?' };
    format!(
        "{endpoint}{separator}response_type=code&client_id={}&redirect_uri={}&scope={}\
         &state={}&nonce={}&code_challenge={}&code_challenge_method=S256",
        oidc::percent_encode(client_id),
        oidc::percent_encode(redirect_uri),
        oidc::percent_encode(SCOPES),
        oidc::percent_encode(state_token),
        oidc::percent_encode(nonce),
        oidc::percent_encode(challenge),
    )
}

/// Consumes the flow the callback names and, on success, signs the person in.
///
/// Every failure is one registry code; the cause is logged here and never put in a URL.
pub async fn complete(
    state: &AppState,
    query: &CallbackQuery,
    browser_state: Option<&str>,
    user_agent: &str,
) -> CallbackOutcome {
    let Some(state_token) = query.state.as_deref().filter(|value| !value.is_empty()) else {
        return failed(ErrorCode::SsoFailed, "state missing", "no state");
    };
    let state_hash = crate::crypto::sha256_hex(state_token.as_bytes());
    // Hashes, not the raw values, so the comparison's timing says nothing about the token.
    let browser_hash = browser_state.map(|value| crate::crypto::sha256_hex(value.as_bytes()));
    if browser_hash.as_deref() != Some(state_hash.as_str()) {
        return failed(
            ErrorCode::SsoFailed,
            "state cookie",
            "the callback did not come from the browser that started this sign-in",
        );
    }
    let attempt = match attempt_for(state, &state_hash).await {
        Ok(Some(attempt)) => attempt,
        Ok(None) => {
            return failed(
                ErrorCode::SsoFailed,
                "attempt",
                "no unexpired attempt for this state",
            );
        }
        Err(error) => return failed(ErrorCode::SsoFailed, "attempt lookup", error),
    };
    match consume_attempt(state, &attempt, &state_hash).await {
        Ok(true) => {}
        Ok(false) => {
            return failed(
                ErrorCode::SsoFailed,
                "attempt",
                "the state was already used",
            );
        }
        Err(error) => return failed(ErrorCode::SsoFailed, "attempt consume", error),
    }

    if let Some(error) = query.error.as_deref() {
        tracing::warn!(
            error,
            description = query.error_description.as_deref().unwrap_or(""),
            "the identity provider refused the sign-in"
        );
        return CallbackOutcome::Failed {
            code: ErrorCode::SsoFailed,
        };
    }
    let Some(code) = query.code.as_deref().filter(|value| !value.is_empty()) else {
        return failed(ErrorCode::SsoFailed, "code", "the callback carried no code");
    };

    let connection = match connection_for(state, attempt.org_id, attempt.connection_id).await {
        Ok(Some(connection)) => connection,
        Ok(None) => {
            return failed(
                ErrorCode::SsoFailed,
                "connection",
                "the connection is gone or disabled",
            );
        }
        Err(error) => return failed(ErrorCode::SsoFailed, "connection", error),
    };
    let policy = egress(state);
    let discovery = match oidc::discover(&policy, &connection.issuer).await {
        Ok(discovery) => discovery,
        Err(error) => return failed(ErrorCode::SsoFailed, "discovery", error),
    };
    let Some(auth) = oidc::client_auth(&discovery) else {
        return failed(
            ErrorCode::SsoFailed,
            "client auth",
            "no client secret method",
        );
    };
    let Some(redirect_uri) = redirect_uri(state) else {
        return failed(
            ErrorCode::SsoFailed,
            "redirect uri",
            "HYPERION_PUBLIC_URL is not set",
        );
    };
    let secret = match client_secret(state, &connection) {
        Ok(secret) => secret,
        Err(error) => return failed(ErrorCode::SsoFailed, "client secret", error),
    };

    let id_token = match oidc::exchange_code(ExchangeInput {
        policy: &policy,
        token_endpoint: &discovery.token_endpoint,
        auth,
        client_id: &connection.client_id,
        client_secret: &secret,
        code,
        redirect_uri: &redirect_uri,
        code_verifier: &attempt.code_verifier,
    })
    .await
    {
        Ok(id_token) => id_token,
        Err(error) => return failed(ErrorCode::SsoFailed, "token exchange", error),
    };
    let claims = match oidc::verify_id_token(TokenInput {
        policy: &policy,
        cache: state.sso_jwks(),
        id_token: &id_token,
        issuer: &connection.issuer,
        jwks_uri: &discovery.jwks_uri,
        client_id: &connection.client_id,
        nonce: &attempt.nonce,
    })
    .await
    {
        Ok(claims) => claims,
        Err(error) => return failed(ErrorCode::SsoFailed, "id token", error),
    };

    let user_id = match resolve_account(state, &connection, &claims).await {
        Ok(Some(user_id)) => user_id,
        Ok(None) => {
            tracing::info!("an SSO sign-in was refused because the email is outside the org");
            return CallbackOutcome::Failed {
                code: ErrorCode::SsoAccountConflict,
            };
        }
        Err(error) => return failed(ErrorCode::SsoFailed, "account", error),
    };

    let session_token = match crate::auth::start_session(state, user_id, user_agent).await {
        Ok((token, _)) => token,
        Err(error) => {
            tracing::warn!(error = ?error, "the SSO session could not be created");
            return CallbackOutcome::Failed {
                code: ErrorCode::SsoFailed,
            };
        }
    };
    record_signed_in(state, &connection, user_id, &claims).await;
    CallbackOutcome::SignedIn {
        return_to: attempt.return_to,
        session_token,
    }
}

/// The pending flow for a state, read before the tenant is known.
async fn attempt_for(
    state: &AppState,
    state_hash: &str,
) -> Result<Option<hyperion_db::models::identity::SsoLoginAttempt>, DbError> {
    let mut tx = state.db().system().await?;
    let attempt = sso::lookup_attempt(&mut tx, state_hash).await?;
    tx.commit().await?;
    Ok(attempt)
}

/// Deletes the flow inside its tenant; `false` means another callback already used it.
async fn consume_attempt(
    state: &AppState,
    attempt: &hyperion_db::models::identity::SsoLoginAttempt,
    state_hash: &str,
) -> Result<bool, DbError> {
    let mut tx = state.db().tenant(attempt.org_id).await?;
    let consumed = sso::consume_attempt(&mut tx, attempt.id, state_hash).await?;
    tx.commit().await?;
    Ok(consumed)
}

async fn connection_for(
    state: &AppState,
    org_id: Uuid,
    connection_id: Uuid,
) -> Result<Option<SsoConnection>, DbError> {
    let mut tx = state.db().tenant(org_id).await?;
    let connection = sso::connection(&mut tx, org_id).await?;
    tx.commit().await?;
    Ok(connection.filter(|row| row.id == connection_id && row.is_enabled))
}

fn client_secret(state: &AppState, connection: &SsoConnection) -> Result<String, String> {
    let plaintext = state
        .cipher()
        .decrypt(&connection.client_secret_ciphertext)
        .map_err(|error| error.to_string())?;
    String::from_utf8(plaintext).map_err(|_| "the client secret is not UTF-8".to_owned())
}

/// The user this sign-in belongs to, or `None` when the email is outside the org.
///
/// The order is the takeover defence: a link, then a member with the same email, then a new user.
/// An email that exists outside the org is never linked.
async fn resolve_account(
    state: &AppState,
    connection: &SsoConnection,
    claims: &IdTokenClaims,
) -> Result<Option<Uuid>, DbError> {
    let mut tx = state.db().tenant(connection.org_id).await?;
    let linked = sso::identity_user(&mut tx, connection.id, &claims.subject).await?;
    let user_id = match linked {
        Some(user_id) => {
            let role = memberships::role_of(&mut tx, connection.org_id, user_id).await?;
            if role.is_none() {
                tx.commit().await?;
                return Ok(None);
            }
            user_id
        }
        None => {
            let existing = users::by_email(&mut tx, &claims.email).await?;
            match existing {
                Some(user) => {
                    let role = memberships::role_of(&mut tx, connection.org_id, user.id).await?;
                    if role.is_none() {
                        tx.commit().await?;
                        return Ok(None);
                    }
                    sso::link_identity(
                        &mut tx,
                        connection.org_id,
                        connection.id,
                        &claims.subject,
                        user.id,
                    )
                    .await?;
                    user.id
                }
                None => {
                    let name = claims.name.clone().unwrap_or_else(|| claims.email.clone());
                    let user =
                        users::create_without_password(&mut tx, &claims.email, &name).await?;
                    memberships::add(
                        &mut tx,
                        connection.org_id,
                        user.id,
                        &connection.default_role,
                    )
                    .await?;
                    sso::link_identity(
                        &mut tx,
                        connection.org_id,
                        connection.id,
                        &claims.subject,
                        user.id,
                    )
                    .await?;
                    user.id
                }
            }
        }
    };
    tx.commit().await?;
    Ok(Some(user_id))
}

async fn record_signed_in(
    state: &AppState,
    connection: &SsoConnection,
    user_id: Uuid,
    claims: &IdTokenClaims,
) {
    let actor = user_id.to_string();
    if let Err(error) = crate::resources::common::audit_as(
        state,
        connection.org_id,
        None,
        "user",
        Some(&actor),
        "sso.signed_in",
        "sso_connection",
        Some(&connection.id.to_string()),
        &serde_json::json!({"subject": claims.subject}),
    )
    .await
    {
        tracing::warn!(error = ?error, "audit event for an SSO sign-in failed");
    }
}

/// True when password login is closed for this org's members.
///
/// # Errors
/// A database failure.
pub async fn requires_sso(state: &AppState, org_id: Uuid) -> Result<bool, DbError> {
    let mut tx = state.db().tenant(org_id).await?;
    let required = sso::requires_sso(&mut tx, org_id).await?;
    tx.commit().await?;
    Ok(required)
}

fn failed(code: ErrorCode, at: &'static str, error: impl std::fmt::Display) -> CallbackOutcome {
    tracing::warn!(at, error = %error, "SSO sign-in failed");
    CallbackOutcome::Failed { code }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn a_return_path_cannot_leave_this_origin() {
        assert_eq!(safe_return_to(Some("/p/abc?tab=runs")), "/p/abc?tab=runs");
        assert_eq!(safe_return_to(Some("https://evil.example/")), "/");
        assert_eq!(safe_return_to(Some("//evil.example/")), "/");
        assert_eq!(safe_return_to(Some("/\\evil.example")), "/");
        assert_eq!(safe_return_to(Some("p/abc")), "/");
        assert_eq!(safe_return_to(None), "/");
    }
}

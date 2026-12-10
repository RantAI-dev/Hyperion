//! One extractor for every credential: a session cookie, an API key or an embed token. A handler
//! names the caller it needs; the credential is resolved once per request.

pub mod embed;
pub mod password;
pub mod rate_limit;
pub mod session;

use axum::extract::FromRequestParts;
use axum::http::Method;
use axum::http::header::{AUTHORIZATION, ORIGIN};
use axum::http::request::Parts;
use chrono::{TimeDelta, Utc};
use hyperion_db::repo::{api_keys, sessions, users};
use uuid::Uuid;

use crate::crypto::sha256_hex;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;

/// Which credential authenticated the request.
#[derive(Debug, Clone)]
pub enum CallerKind {
    User(UserCaller),
    ApiKey(ApiKeyCaller),
    Embed(EmbedCaller),
}

/// A signed-in person, through a session cookie.
#[derive(Debug, Clone)]
pub struct UserCaller {
    pub user_id: Uuid,
    pub session_id: Uuid,
    pub is_instance_admin: bool,
}

/// A program, through `Authorization: Bearer hyp_sk_…`.
#[derive(Debug, Clone)]
pub struct ApiKeyCaller {
    pub id: Uuid,
    pub org_id: Uuid,
    /// `None` for an org-level key, which reaches every project in its org.
    pub project_id: Option<Uuid>,
    pub scopes: Vec<String>,
}

/// A host product's frontend, through an embed token.
#[derive(Debug, Clone)]
pub struct EmbedCaller {
    pub key_id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub target: Option<Uuid>,
    pub views: Vec<String>,
    pub permissions: Vec<String>,
    pub sub: Option<String>,
}

/// The authenticated caller of one request.
#[derive(Debug, Clone)]
pub struct Caller {
    pub kind: CallerKind,
}

impl Caller {
    #[must_use]
    pub fn user(&self) -> Option<&UserCaller> {
        match &self.kind {
            CallerKind::User(user) => Some(user),
            _ => None,
        }
    }

    #[must_use]
    pub fn api_key(&self) -> Option<&ApiKeyCaller> {
        match &self.kind {
            CallerKind::ApiKey(key) => Some(key),
            _ => None,
        }
    }

    #[must_use]
    pub fn embed(&self) -> Option<&EmbedCaller> {
        match &self.kind {
            CallerKind::Embed(embed) => Some(embed),
            _ => None,
        }
    }

    /// `user`, `api_key` or `embed`: the audit event's actor type.
    #[must_use]
    pub fn actor_type(&self) -> &'static str {
        match &self.kind {
            CallerKind::User(_) => "user",
            CallerKind::ApiKey(_) => "api_key",
            CallerKind::Embed(_) => "embed",
        }
    }

    /// The id to put in the audit event's `actor_id`.
    #[must_use]
    pub fn actor_id(&self) -> Option<String> {
        match &self.kind {
            CallerKind::User(user) => Some(user.user_id.to_string()),
            CallerKind::ApiKey(key) => Some(key.id.to_string()),
            CallerKind::Embed(embed) => Some(embed.key_id.to_string()),
        }
    }

    /// The signed-in person, or `403 permission_denied`: programs and embeds are not people.
    ///
    /// # Errors
    /// `403 permission_denied` when the caller is not a session.
    pub fn require_user(&self) -> ApiResult<&UserCaller> {
        self.user()
            .ok_or_else(|| AppError::forbidden().message("This endpoint needs a signed-in person."))
    }

    /// True when an embed token may use this view on this request.
    #[must_use]
    pub fn has_embed_view(&self, view: &str) -> bool {
        match self.embed() {
            Some(embed) => embed.views.iter().any(|granted| granted == view),
            None => true,
        }
    }

    /// The target an embed token is pinned to, if any.
    #[must_use]
    pub fn embed_target(&self) -> Option<Uuid> {
        self.embed().and_then(|embed| embed.target)
    }
}

fn bearer_token(parts: &Parts) -> Option<&str> {
    let value = parts.headers.get(AUTHORIZATION)?.to_str().ok()?;
    let (scheme, token) = value.split_once(' ')?;
    if !scheme.eq_ignore_ascii_case("bearer") || token.is_empty() {
        return None;
    }
    Some(token)
}

fn is_mutation(method: &Method) -> bool {
    matches!(
        *method,
        Method::POST | Method::PUT | Method::PATCH | Method::DELETE
    )
}

impl FromRequestParts<AppState> for Caller {
    type Rejection = AppError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ApiResult<Self> {
        if parts.headers.contains_key(AUTHORIZATION) {
            let token = bearer_token(parts).ok_or_else(AppError::unauthenticated)?;
            if token.starts_with("hyp_sk_") {
                return api_key_caller(state, token).await;
            }
            if token.matches('.').count() == 2 {
                let origin = parts
                    .headers
                    .get(ORIGIN)
                    .and_then(|value| value.to_str().ok());
                return embed::caller(state, token, origin).await;
            }
            return Err(AppError::unauthenticated());
        }
        session_caller(parts, state).await
    }
}

async fn api_key_caller(state: &AppState, token: &str) -> ApiResult<Caller> {
    let hash = sha256_hex(token.as_bytes());
    let mut tx = state.db().system().await?;
    let found = api_keys::lookup(&mut tx, &hash).await?;
    let key = found.ok_or_else(AppError::unauthenticated)?;
    api_keys::touch(&mut tx, key.id).await?;
    tx.commit().await?;
    crate::access::note_tenant(key.org_id);
    Ok(Caller {
        kind: CallerKind::ApiKey(ApiKeyCaller {
            id: key.id,
            org_id: key.org_id,
            project_id: key.project_id,
            scopes: key.scopes,
        }),
    })
}

async fn session_caller(parts: &Parts, state: &AppState) -> ApiResult<Caller> {
    let token =
        session::token_from_cookies(&parts.headers).ok_or_else(AppError::unauthenticated)?;
    let hash = sha256_hex(token.as_bytes());
    let mut tx = state.db().system().await?;
    let session = sessions::by_token_hash(&mut tx, &hash)
        .await?
        .ok_or_else(AppError::unauthenticated)?;
    let user = users::by_id(&mut tx, session.user_id)
        .await?
        .ok_or_else(AppError::unauthenticated)?;
    let now = Utc::now();
    let expiry = now + TimeDelta::days(session::SESSION_DAYS);
    // Sliding expiry: push the deadline forward on use, but write at most once a day.
    if session.expires_at - now < TimeDelta::days(session::SESSION_DAYS - 1) {
        sessions::extend(&mut tx, session.id, expiry).await?;
    }
    tx.commit().await?;

    if is_mutation(&parts.method) {
        let csrf = parts
            .headers
            .get("x-requested-with")
            .and_then(|value| value.to_str().ok());
        if csrf != Some("hyperion") {
            return Err(AppError::forbidden()
                .message("A mutating request with a session needs the X-Requested-With header."));
        }
    }

    crate::access::note_user(user.id);
    Ok(Caller {
        kind: CallerKind::User(UserCaller {
            user_id: user.id,
            session_id: session.id,
            is_instance_admin: user.is_instance_admin,
        }),
    })
}

/// Creates a session token, stores its hash and returns the token for the cookie.
///
/// # Errors
/// A database failure.
pub async fn start_session(
    state: &AppState,
    user_id: Uuid,
    user_agent: &str,
) -> ApiResult<(String, Uuid)> {
    let token = crate::crypto::encode_token(&crate::crypto::random_bytes::<32>());
    let hash = sha256_hex(token.as_bytes());
    let expires_at = Utc::now() + TimeDelta::days(session::SESSION_DAYS);
    let mut tx = state.db().system().await?;
    let session = sessions::create(&mut tx, user_id, &hash, expires_at, user_agent).await?;
    tx.commit().await?;
    Ok((token, session.id))
}

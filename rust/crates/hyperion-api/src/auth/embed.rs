//! Embed tokens: HS256 JWTs signed by a host product with an embed key secret. The token names the
//! org and project, the views and permissions it carries, and optionally one target.

use std::collections::HashSet;

use chrono::Utc;
use hyperion_db::repo::embed_keys;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::auth::Caller;
use crate::auth::CallerKind;
use crate::auth::EmbedCaller;
use crate::error::{ApiResult, AppError};
use crate::state::AppState;

/// Longest lifetime a token may ask for.
pub const MAX_LIFETIME_SECONDS: i64 = 3_600;
/// Clock skew allowed on `exp`.
pub const LEEWAY_SECONDS: u64 = 30;

/// The claims an embed token carries, per `docs/api.md`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct EmbedClaims {
    pub iss: String,
    pub org: Uuid,
    pub project: Uuid,
    #[serde(default)]
    pub target: Option<Uuid>,
    #[serde(default)]
    pub views: Vec<String>,
    #[serde(default)]
    pub permissions: Vec<String>,
    #[serde(default)]
    pub sub: Option<String>,
    pub iat: i64,
    pub exp: i64,
}

/// Checks the token's signature, lifetime, key and origin and returns the caller.
///
/// # Errors
/// `401 unauthenticated` for anything wrong with the token; `403 permission_denied` when the key
/// restricts origins and this request's `Origin` is not one of them.
pub async fn caller(state: &AppState, token: &str, origin: Option<&str>) -> ApiResult<Caller> {
    let header = decode_header(token).map_err(|_| AppError::unauthenticated())?;
    let kid = header
        .kid
        .as_deref()
        .ok_or_else(AppError::unauthenticated)?
        .to_owned();
    let key_id = Uuid::parse_str(&kid).map_err(|_| AppError::unauthenticated())?;

    let mut tx = state.db().system().await?;
    let key = embed_keys::lookup(&mut tx, key_id).await?;
    drop(tx);
    let key = key.ok_or_else(AppError::unauthenticated)?;

    let secret = state
        .cipher()
        .decrypt(&key.secret_ciphertext)
        .map_err(|_| AppError::unauthenticated())?;

    let mut validation = Validation::new(Algorithm::HS256);
    validation.leeway = LEEWAY_SECONDS;
    validation.required_spec_claims = HashSet::from(["exp".to_owned()]);
    let decoding = DecodingKey::from_secret(&secret).map_err(|_| AppError::unauthenticated())?;
    let decoded = decode::<EmbedClaims>(token, &decoding, &validation)
        .map_err(|_| AppError::unauthenticated())?;
    let claims = decoded.claims;

    if claims.iss != kid || claims.org != key.org_id {
        return Err(AppError::unauthenticated());
    }
    if claims.exp <= claims.iat || claims.exp - claims.iat > MAX_LIFETIME_SECONDS {
        return Err(AppError::unauthenticated());
    }
    // A clock ahead of ours is skew, up to LEEWAY_SECONDS; further than that is a forged `iat`.
    if claims.iat > Utc::now().timestamp() + i64::try_from(LEEWAY_SECONDS).unwrap_or(i64::MAX) {
        return Err(AppError::unauthenticated());
    }

    let mut tx = state.db().tenant(key.org_id).await?;
    let stored = embed_keys::get(&mut tx, key.org_id, key.id).await?;
    drop(tx);
    let stored = stored
        .filter(|row| row.revoked_at.is_none())
        .ok_or_else(AppError::unauthenticated)?;
    if !stored.allowed_origins.is_empty() {
        // A restricted key is only usable from a browser page on one of its sites. `null` is the
        // opaque origin of a sandboxed page, not a match.
        let allowed =
            origin.is_some_and(|origin| stored.allowed_origins.iter().any(|site| site == origin));
        if !allowed {
            return Err(AppError::forbidden()
                .message("This embed key does not allow requests from that site."));
        }
    }

    Ok(Caller {
        kind: CallerKind::Embed(EmbedCaller {
            key_id: key.id,
            org_id: key.org_id,
            project_id: claims.project,
            target: claims.target,
            views: claims.views,
            permissions: claims.permissions,
            sub: claims.sub,
        }),
    })
}

//! The per-org SCIM bearer token. The token identifies the org; the handler then opens that
//! tenant transaction, so row-level security applies to every SCIM query.

use axum::extract::FromRequestParts;
use axum::http::header::AUTHORIZATION;
use axum::http::request::Parts;
use hyperion_db::repo::scim;
use uuid::Uuid;

use crate::crypto::sha256_hex;
use crate::state::AppState;

use super::error::{ScimError, ScimResult};

/// The org and token a `/scim/v2` request authenticated with.
#[derive(Debug, Clone, Copy)]
pub struct ScimAccess {
    pub org_id: Uuid,
    pub token_id: Uuid,
}

impl FromRequestParts<AppState> for ScimAccess {
    type Rejection = ScimError;

    async fn from_request_parts(parts: &mut Parts, state: &AppState) -> ScimResult<Self> {
        let header = parts
            .headers
            .get(AUTHORIZATION)
            .and_then(|value| value.to_str().ok())
            .ok_or_else(ScimError::unauthenticated)?;
        let (scheme, token) = header
            .split_once(' ')
            .ok_or_else(ScimError::unauthenticated)?;
        if !scheme.eq_ignore_ascii_case("bearer") || !token.starts_with("hyp_scim_") {
            return Err(ScimError::unauthenticated());
        }
        let hash = sha256_hex(token.as_bytes());
        let mut tx = state.db().system().await?;
        let found = scim::lookup_token(&mut tx, &hash).await?;
        if let Some(found) = &found {
            scim::touch_token(&mut tx, found.id).await?;
        }
        tx.commit().await?;
        let found = found.ok_or_else(ScimError::unauthenticated)?;
        crate::access::note_tenant(found.org_id);
        Ok(Self {
            org_id: found.org_id,
            token_id: found.id,
        })
    }
}

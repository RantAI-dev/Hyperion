//! What every handler shares: the database, the parsed configuration, the cipher, the login
//! throttle and the playground's call budget. Cloned per request; the expensive parts are behind
//! `Arc`.

use std::sync::Arc;

use hyperion_db::Db;
use hyperion_db::crypto::Cipher;

use crate::auth::oidc::JwksCache;
use crate::auth::rate_limit::LoginLimiter;
use crate::config::{ApiConfig, ConfigError};
use crate::playground_limit::PlaygroundLimiter;

#[derive(Clone)]
pub struct AppState {
    db: Db,
    config: Arc<ApiConfig>,
    cipher: Arc<Cipher>,
    logins: Arc<LoginLimiter>,
    playground: Arc<PlaygroundLimiter>,
    sso_jwks: Arc<JwksCache>,
}

impl AppState {
    /// Builds the state, turning `HYPERION_ENCRYPTION_KEY` into a cipher.
    ///
    /// # Errors
    /// [`ConfigError`] when the key is not 32 bytes.
    pub fn new(db: Db, config: ApiConfig) -> Result<Self, ConfigError> {
        let cipher = Cipher::new(&config.encryption_key).map_err(|_| ConfigError {
            variable: "HYPERION_ENCRYPTION_KEY",
            reason: "must be 64 hex characters or base64 of exactly 32 bytes".into(),
        })?;
        Ok(Self {
            db,
            config: Arc::new(config),
            cipher: Arc::new(cipher),
            logins: Arc::new(LoginLimiter::new()),
            playground: Arc::new(PlaygroundLimiter::new()),
            sso_jwks: Arc::new(JwksCache::new()),
        })
    }

    #[must_use]
    pub fn db(&self) -> &Db {
        &self.db
    }

    #[must_use]
    pub fn config(&self) -> &ApiConfig {
        &self.config
    }

    #[must_use]
    pub fn cipher(&self) -> &Cipher {
        &self.cipher
    }

    #[must_use]
    pub fn logins(&self) -> &LoginLimiter {
        &self.logins
    }

    #[must_use]
    pub fn playground(&self) -> &PlaygroundLimiter {
        &self.playground
    }

    /// The keys fetched from identity providers, shared by every sign-in in this process.
    #[must_use]
    pub fn sso_jwks(&self) -> &JwksCache {
        &self.sso_jwks
    }
}

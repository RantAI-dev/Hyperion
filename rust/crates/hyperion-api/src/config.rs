//! The environment, parsed once at startup. Every variable is documented in
//! `docs/configuration.md`; an invalid one stops the process with a message that names it and never
//! echoes its value.

use std::net::SocketAddr;
use std::path::{Path, PathBuf};

use hyperion_core::config::{self, Lookup};
use hyperion_db::crypto::{KeyError, load_key};
use hyperion_providers::AlertEndpoints;

pub use hyperion_core::config::ConfigError;

/// Everything the server reads from the environment, resolved into typed values.
#[derive(Clone)]
pub struct ApiConfig {
    /// `HYPERION_DATABASE_URL`: the Postgres URL.
    pub database_url: String,
    /// `HYPERION_LISTEN`: the address to bind, `0.0.0.0:8080` by default.
    pub listen: SocketAddr,
    /// `HYPERION_PUBLIC_URL`: the URL people reach this instance at, used in links.
    pub public_url: Option<String>,
    /// `HYPERION_ENCRYPTION_KEY`: 32 bytes for AES-256-GCM, from the variable or the key file.
    pub encryption_key: Vec<u8>,
    /// `HYPERION_OPEN_SIGNUP`: whether anyone may create an account.
    pub open_signup: bool,
    /// `HYPERION_TRUST_PROXY`: whether `X-Forwarded-For` names the client. Only set behind a proxy
    /// that overwrites the header; otherwise a caller could choose its own IP for the throttle.
    pub trust_proxy: bool,
    /// `HYPERION_COOKIE_SECURE`: whether the session cookie carries `Secure`.
    pub cookie_secure: bool,
    /// `HYPERION_WEB_DIR`: the built web app, served at `/`.
    pub web_dir: Option<PathBuf>,
    /// `HYPERION_EMBED_DIR`: the built `<hyperion-*>` components, served at `/embed/hyperion.js`.
    pub embed_dir: Option<PathBuf>,
    /// `HYPERION_MAX_BODY_BYTES`: the largest request body accepted.
    pub max_body_bytes: usize,
    /// `HYPERION_GUARD_MAX_TEXT_BYTES`: the longest text the guard routes accept.
    pub max_guard_text_bytes: usize,
    /// `HYPERION_ALLOW_INSECURE_WEBHOOKS`: whether a webhook may use `http://`.
    pub allow_insecure_webhooks: bool,
    /// `HYPERION_ALLOW_PRIVATE_NETWORKS`: whether targets may resolve to private addresses.
    pub allow_private_networks: bool,
    /// `HYPERION_SLACK_WEBHOOK_BASE_URLS` and the PagerDuty Events API URLs, read by both this
    /// process (which validates a channel when it is saved and tests it) and the worker.
    pub alerts: AlertEndpoints,
}

// Written by hand so neither the key nor the database password can reach a log through `{:?}`.
impl std::fmt::Debug for ApiConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ApiConfig")
            .field(
                "database_url",
                &hyperion_db::pool::url_without_password(&self.database_url),
            )
            .field("listen", &self.listen)
            .field("public_url", &self.public_url)
            .field("encryption_key", &"[redacted]")
            .field("open_signup", &self.open_signup)
            .field("trust_proxy", &self.trust_proxy)
            .field("cookie_secure", &self.cookie_secure)
            .field("web_dir", &self.web_dir)
            .field("embed_dir", &self.embed_dir)
            .field("max_body_bytes", &self.max_body_bytes)
            .field("allow_insecure_webhooks", &self.allow_insecure_webhooks)
            .field("allow_private_networks", &self.allow_private_networks)
            .field("alerts", &self.alerts)
            .finish()
    }
}

const DEFAULT_LISTEN: &str = "0.0.0.0:8080";
/// Where a release archive keeps the web app and the embed bundle, relative to the directory above
/// the binary's: `<prefix>/bin/hyperion` and `<prefix>/share/hyperion/{web,embed}`.
const INSTALLED_ASSETS: &str = "share/hyperion";
const DEFAULT_MAX_GUARD_TEXT_BYTES: usize = 65_536;

impl ApiConfig {
    /// Reads and validates every variable. See `docs/configuration.md`.
    ///
    /// With no key configured, this creates `HYPERION_DATA_DIR/encryption.key`: the server is the
    /// process that owns the key, and a separate worker only ever reads it.
    ///
    /// # Errors
    /// [`ConfigError`] naming the first variable that is missing or invalid.
    pub fn from_env() -> Result<Self, ConfigError> {
        Self::from_lookup(&process_environment)
    }

    /// Reads the configuration from an injected source. `from_env` is the thin wrapper over the
    /// process environment; a test supplies a map and never touches `std::env`.
    ///
    /// # Errors
    /// [`ConfigError`] naming the first variable that is missing or invalid.
    pub fn from_lookup(lookup: Lookup<'_>) -> Result<Self, ConfigError> {
        let database_url = match config::required(lookup, "HYPERION_DATABASE_URL") {
            Ok(url) => url,
            Err(_) => config::required(lookup, "DATABASE_URL")?,
        };
        let listen = match config::optional(lookup, "HYPERION_LISTEN")? {
            Some(value) => value.parse::<SocketAddr>().map_err(|_| {
                ConfigError::new("HYPERION_LISTEN", "is not a `host:port` socket address")
            })?,
            None => DEFAULT_LISTEN.parse().map_err(|_| {
                ConfigError::new("HYPERION_LISTEN", "is not a `host:port` socket address")
            })?,
        };
        let public_url = config::public_url(lookup)?;
        let encryption_key = load_key(
            config::optional(lookup, "HYPERION_ENCRYPTION_KEY")?.as_deref(),
            &config::data_directory(lookup)?,
            true,
        )
        .map_err(key_error)?;
        let open_signup = config::boolean(lookup, "HYPERION_OPEN_SIGNUP")?.unwrap_or(false);
        let trust_proxy = config::boolean(lookup, "HYPERION_TRUST_PROXY")?.unwrap_or(false);
        let cookie_secure = config::boolean(lookup, "HYPERION_COOKIE_SECURE")?.unwrap_or(true);
        let web_dir = directory(lookup, "HYPERION_WEB_DIR", "web")?;
        let embed_dir = directory(lookup, "HYPERION_EMBED_DIR", "embed")?;
        let max_body_bytes = config::max_body_bytes(lookup)?;
        let max_guard_text_bytes = config::bounded(
            lookup,
            "HYPERION_GUARD_MAX_TEXT_BYTES",
            1_usize,
            104_857_600_usize,
        )?
        .unwrap_or(DEFAULT_MAX_GUARD_TEXT_BYTES);
        let allow_insecure_webhooks =
            config::boolean(lookup, "HYPERION_ALLOW_INSECURE_WEBHOOKS")?.unwrap_or(false);
        let allow_private_networks =
            config::boolean(lookup, "HYPERION_ALLOW_PRIVATE_NETWORKS")?.unwrap_or(false);
        let alerts = AlertEndpoints::from_lookup(lookup)?;
        Ok(Self {
            database_url,
            listen,
            public_url,
            encryption_key,
            open_signup,
            trust_proxy,
            cookie_secure,
            web_dir,
            embed_dir,
            max_body_bytes,
            max_guard_text_bytes,
            allow_insecure_webhooks,
            allow_private_networks,
            alerts,
        })
    }
}

fn process_environment(name: &'static str) -> Result<Option<String>, ConfigError> {
    match std::env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(ConfigError::new(name, "is not valid UTF-8")),
    }
}

/// The directory a variable names, or, when it is unset, the one an installed release keeps beside
/// the binary, so `hyperion serve` from the install script serves the web app with no setup.
fn directory(
    lookup: Lookup<'_>,
    name: &'static str,
    installed: &str,
) -> Result<Option<PathBuf>, ConfigError> {
    match config::optional(lookup, name)? {
        None => {
            // Resolved, so a symlink such as ~/.local/bin/hyperion leads back to the install.
            let exe = std::env::current_exe().and_then(std::fs::canonicalize).ok();
            Ok(installed_directory(exe.as_deref(), installed))
        }
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_dir() {
                Ok(Some(path))
            } else {
                Err(ConfigError::new(name, "is not a directory"))
            }
        }
    }
}

/// `<prefix>/share/hyperion/<leaf>` for a binary at `<prefix>/bin/hyperion`, when it exists.
fn installed_directory(exe: Option<&Path>, leaf: &str) -> Option<PathBuf> {
    let prefix = exe?.parent()?.parent()?;
    let path = prefix.join(INSTALLED_ASSETS).join(leaf);
    path.is_dir().then_some(path)
}

fn key_error(error: KeyError) -> ConfigError {
    ConfigError::with("HYPERION_ENCRYPTION_KEY", error.to_string())
}

#[cfg(test)]
mod tests;

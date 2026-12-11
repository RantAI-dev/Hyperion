//! The environment, parsed once at startup. Every variable is documented in
//! `docs/configuration.md`; an invalid one stops the process with a message that names it and never
//! echoes its value.

use std::borrow::Cow;
use std::fmt;
use std::net::SocketAddr;
use std::path::PathBuf;

use hyperion_db::crypto::{KeyError, load_key};

/// Something the environment got wrong. The message names the variable, never its value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigError {
    pub variable: &'static str,
    pub reason: Cow<'static, str>,
}

impl ConfigError {
    const fn new(variable: &'static str, reason: &'static str) -> Self {
        Self {
            variable,
            reason: Cow::Borrowed(reason),
        }
    }

    /// A reason built at runtime, such as the path a key file was expected at.
    fn with(variable: &'static str, reason: impl Into<Cow<'static, str>>) -> Self {
        Self {
            variable,
            reason: reason.into(),
        }
    }
}

impl fmt::Display for ConfigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.variable, self.reason)
    }
}

impl std::error::Error for ConfigError {}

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
            .finish()
    }
}

const DEFAULT_LISTEN: &str = "0.0.0.0:8080";
const DEFAULT_DATA_DIR: &str = "./.hyperion";
const DEFAULT_MAX_BODY_BYTES: usize = 10 * 1024 * 1024;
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
        let database_url = match required("HYPERION_DATABASE_URL") {
            Ok(url) => url,
            Err(_) => required("DATABASE_URL")?,
        };
        let listen = match optional("HYPERION_LISTEN")? {
            Some(value) => value.parse::<SocketAddr>().map_err(|_| {
                ConfigError::new("HYPERION_LISTEN", "is not a `host:port` socket address")
            })?,
            None => DEFAULT_LISTEN.parse().map_err(|_| {
                ConfigError::new("HYPERION_LISTEN", "is not a `host:port` socket address")
            })?,
        };
        let public_url = optional("HYPERION_PUBLIC_URL")?;
        if let Some(url) = &public_url
            && !(url.starts_with("https://") || url.starts_with("http://"))
        {
            return Err(ConfigError::new(
                "HYPERION_PUBLIC_URL",
                "must start with http:// or https://",
            ));
        }
        let encryption_key = load_key(
            optional("HYPERION_ENCRYPTION_KEY")?.as_deref(),
            &data_directory()?,
            true,
        )
        .map_err(key_error)?;
        let open_signup = boolean("HYPERION_OPEN_SIGNUP")?.unwrap_or(false);
        let trust_proxy = boolean("HYPERION_TRUST_PROXY")?.unwrap_or(false);
        let cookie_secure = boolean("HYPERION_COOKIE_SECURE")?.unwrap_or(true);
        let web_dir = directory("HYPERION_WEB_DIR")?;
        let embed_dir = directory("HYPERION_EMBED_DIR")?;
        let max_body_bytes = match optional("HYPERION_MAX_BODY_BYTES")? {
            Some(value) => {
                let bytes = value.parse::<usize>().map_err(|_| {
                    ConfigError::new("HYPERION_MAX_BODY_BYTES", "is not a whole number of bytes")
                })?;
                if bytes == 0 || bytes > 1024 * 1024 * 1024 {
                    return Err(ConfigError::new(
                        "HYPERION_MAX_BODY_BYTES",
                        "must be between 1 and 1073741824",
                    ));
                }
                bytes
            }
            None => DEFAULT_MAX_BODY_BYTES,
        };
        let max_guard_text_bytes = match optional("HYPERION_GUARD_MAX_TEXT_BYTES")? {
            Some(value) => {
                let bytes = value.parse::<usize>().map_err(|_| {
                    ConfigError::new(
                        "HYPERION_GUARD_MAX_TEXT_BYTES",
                        "is not a whole number of bytes",
                    )
                })?;
                if bytes == 0 || bytes > 100 * 1024 * 1024 {
                    return Err(ConfigError::new(
                        "HYPERION_GUARD_MAX_TEXT_BYTES",
                        "must be between 1 and 104857600",
                    ));
                }
                bytes
            }
            None => DEFAULT_MAX_GUARD_TEXT_BYTES,
        };
        let allow_insecure_webhooks = boolean("HYPERION_ALLOW_INSECURE_WEBHOOKS")?.unwrap_or(false);
        let allow_private_networks = boolean("HYPERION_ALLOW_PRIVATE_NETWORKS")?.unwrap_or(false);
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
        })
    }
}

fn required(name: &'static str) -> Result<String, ConfigError> {
    match std::env::var(name) {
        Ok(value) if !value.trim().is_empty() => Ok(value),
        Ok(_) => Err(ConfigError::new(name, "must not be empty")),
        Err(std::env::VarError::NotPresent) => Err(ConfigError::new(name, "is required")),
        Err(std::env::VarError::NotUnicode(_)) => Err(ConfigError::new(name, "is not valid UTF-8")),
    }
}

fn optional(name: &'static str) -> Result<Option<String>, ConfigError> {
    match std::env::var(name) {
        Ok(value) if value.trim().is_empty() => Ok(None),
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(ConfigError::new(name, "is not valid UTF-8")),
    }
}

fn boolean(name: &'static str) -> Result<Option<bool>, ConfigError> {
    match optional(name)?.as_deref() {
        None => Ok(None),
        Some("true") => Ok(Some(true)),
        Some("false") => Ok(Some(false)),
        Some(_) => Err(ConfigError::new(name, "must be `true` or `false`")),
    }
}

fn directory(name: &'static str) -> Result<Option<PathBuf>, ConfigError> {
    match optional(name)? {
        None => Ok(None),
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

/// `HYPERION_DATA_DIR`, which may not exist yet: the key loader creates it when it writes a key.
fn data_directory() -> Result<PathBuf, ConfigError> {
    Ok(match optional("HYPERION_DATA_DIR")? {
        Some(value) => PathBuf::from(value),
        None => PathBuf::from(DEFAULT_DATA_DIR),
    })
}

fn key_error(error: KeyError) -> ConfigError {
    ConfigError::with("HYPERION_ENCRYPTION_KEY", error.to_string())
}

//! What a worker process reads from the environment, parsed once at startup.
//!
//! Every variable is documented in `docs/configuration.md`. An invalid value stops the process
//! with a message naming the variable, never echoing its value.
use std::borrow::Cow;
use std::fmt;
use std::path::PathBuf;
use std::time::Duration;

use hyperion_db::crypto::{KeyError, load_key};
use hyperion_providers::EgressPolicy;

/// Something the environment got wrong.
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

/// The job kinds the worker knows. `kinds` in the config narrows this list.
pub const ALL_KINDS: [&str; 5] = [
    "eval_run",
    "redteam_scan",
    "online_eval",
    "webhook",
    "judge_calibrate",
];

/// Everything one worker needs.
#[derive(Clone)]
pub struct WorkerConfig {
    /// `HYPERION_DATABASE_URL`: the Postgres URL.
    pub database_url: String,
    /// `HYPERION_WORKER_ID`: the lease name. Defaults to hostname and process id.
    pub worker_id: String,
    /// `HYPERION_WORKER_CONCURRENCY`: jobs in flight at once. Default 4.
    pub concurrency: usize,
    /// `HYPERION_WORKER_KINDS`: comma-separated job kinds. Default all.
    pub kinds: Vec<String>,
    /// `HYPERION_WORKER_POLL_MS`: how long to wait when the queue is empty. Default 1000.
    pub poll_interval: Duration,
    /// `HYPERION_WORKER_STALE_SECONDS`: when another worker may take a silent job. Default 300.
    pub stale_seconds: i32,
    /// `HYPERION_WORKER_HEARTBEAT_SECONDS`: how often a running job extends its lease. Default 30.
    pub heartbeat_seconds: u64,
    /// `HYPERION_WORKER_STOP_TIMEOUT_SECONDS`: how long running handlers get on shutdown.
    pub stop_timeout_seconds: u64,
    /// `HYPERION_WORKER_RETENTION_DAYS`: trace retention; 0 keeps everything. Default 30.
    pub retention_days: u64,
    /// `HYPERION_STRICT_EGRESS`: block private networks for targets, judges and webhooks.
    pub egress: EgressPolicy,
    /// `HYPERION_ENCRYPTION_KEY`, or `HYPERION_DATA_DIR/encryption.key`. A worker never creates a
    /// key: it must read the one the server wrote, or it decrypts nothing.
    pub encryption_key: Vec<u8>,
}

// Written by hand so neither the key nor the database password can reach a log through `{:?}`.
impl std::fmt::Debug for WorkerConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("WorkerConfig")
            .field(
                "database_url",
                &hyperion_db::pool::url_without_password(&self.database_url),
            )
            .field("worker_id", &self.worker_id)
            .field("concurrency", &self.concurrency)
            .field("kinds", &self.kinds)
            .field("poll_interval", &self.poll_interval)
            .field("stale_seconds", &self.stale_seconds)
            .field("heartbeat_seconds", &self.heartbeat_seconds)
            .field("stop_timeout_seconds", &self.stop_timeout_seconds)
            .field("retention_days", &self.retention_days)
            .field("egress", &self.egress)
            .field("encryption_key", &"[redacted]")
            .finish()
    }
}

const DEFAULT_CONCURRENCY: usize = 4;
const DEFAULT_DATA_DIR: &str = "./.hyperion";
const DEFAULT_POLL_MS: u64 = 1_000;
const DEFAULT_STALE_SECONDS: i32 = 300;
const DEFAULT_HEARTBEAT_SECONDS: u64 = 30;
const DEFAULT_STOP_TIMEOUT_SECONDS: u64 = 30;
const DEFAULT_RETENTION_DAYS: u64 = 30;
const DEFAULT_MAX_BODY_BYTES: usize = 10 * 1024 * 1024;

impl WorkerConfig {
    /// Reads and validates every variable.
    ///
    /// # Errors
    /// [`ConfigError`] naming the first variable that is missing or invalid.
    pub fn from_env() -> Result<Self, ConfigError> {
        let database_url = match required("HYPERION_DATABASE_URL") {
            Ok(url) => url,
            Err(_) => required("DATABASE_URL")?,
        };
        let worker_id = optional("HYPERION_WORKER_ID")?.unwrap_or_else(default_worker_id);
        let concurrency = match optional("HYPERION_WORKER_CONCURRENCY")? {
            Some(value) => usize::try_from(bounded("HYPERION_WORKER_CONCURRENCY", &value, 1, 64)?)
                .unwrap_or(DEFAULT_CONCURRENCY),
            None => DEFAULT_CONCURRENCY,
        };
        let kinds = match optional("HYPERION_WORKER_KINDS")? {
            None => ALL_KINDS.iter().map(|kind| (*kind).to_owned()).collect(),
            Some(value) => parse_kinds(&value)?,
        };
        let poll_interval = Duration::from_millis(match optional("HYPERION_WORKER_POLL_MS")? {
            Some(value) => bounded("HYPERION_WORKER_POLL_MS", &value, 10, 60_000)? as u64,
            None => DEFAULT_POLL_MS,
        });
        let stale_seconds = match optional("HYPERION_WORKER_STALE_SECONDS")? {
            Some(value) => bounded("HYPERION_WORKER_STALE_SECONDS", &value, 30, 86_400)?,
            None => DEFAULT_STALE_SECONDS,
        };
        let heartbeat_seconds = match optional("HYPERION_WORKER_HEARTBEAT_SECONDS")? {
            Some(value) => bounded("HYPERION_WORKER_HEARTBEAT_SECONDS", &value, 5, 3_600)? as u64,
            None => DEFAULT_HEARTBEAT_SECONDS,
        };
        let stop_timeout_seconds = match optional("HYPERION_WORKER_STOP_TIMEOUT_SECONDS")? {
            Some(value) => bounded("HYPERION_WORKER_STOP_TIMEOUT_SECONDS", &value, 1, 600)? as u64,
            None => DEFAULT_STOP_TIMEOUT_SECONDS,
        };
        let retention_days = match optional("HYPERION_WORKER_RETENTION_DAYS")? {
            Some(value) => bounded("HYPERION_WORKER_RETENTION_DAYS", &value, 0, 3_650)? as u64,
            None => DEFAULT_RETENTION_DAYS,
        };
        check_lease_timing(heartbeat_seconds, stale_seconds)?;
        let strict_egress = boolean("HYPERION_STRICT_EGRESS")?.unwrap_or(false);
        let max_body_bytes = match optional("HYPERION_MAX_BODY_BYTES")? {
            Some(value) => {
                bounded("HYPERION_MAX_BODY_BYTES", &value, 1_024, 1_073_741_824)? as usize
            }
            None => DEFAULT_MAX_BODY_BYTES,
        };
        let encryption_key = load_key(
            optional("HYPERION_ENCRYPTION_KEY")?.as_deref(),
            &data_directory()?,
            false,
        )
        .map_err(key_error)?;
        Ok(Self {
            database_url,
            worker_id,
            concurrency,
            kinds,
            poll_interval,
            stale_seconds,
            heartbeat_seconds,
            stop_timeout_seconds,
            retention_days,
            egress: EgressPolicy {
                allow_private_networks: !strict_egress,
                max_body_bytes,
            },
            encryption_key,
        })
    }

    /// A config the tests build without touching the process environment.
    #[must_use]
    pub fn for_test(database_url: impl Into<String>) -> Self {
        Self {
            database_url: database_url.into(),
            worker_id: "test-worker".to_owned(),
            concurrency: 1,
            kinds: ALL_KINDS.iter().map(|kind| (*kind).to_owned()).collect(),
            poll_interval: Duration::from_millis(10),
            stale_seconds: DEFAULT_STALE_SECONDS,
            heartbeat_seconds: 1,
            stop_timeout_seconds: 1,
            retention_days: DEFAULT_RETENTION_DAYS,
            egress: EgressPolicy::default(),
            encryption_key: vec![7_u8; 32],
        }
    }
}

/// A beat slower than half the stale window would let the requeue take a job from a worker that is
/// still running it. The queue stores how many attempts a job gets; there is no second setting.
fn check_lease_timing(heartbeat_seconds: u64, stale_seconds: i32) -> Result<(), ConfigError> {
    let stale = u64::try_from(stale_seconds).unwrap_or(u64::MAX);
    if heartbeat_seconds.saturating_mul(2) < stale {
        return Ok(());
    }
    Err(ConfigError::new(
        "HYPERION_WORKER_STALE_SECONDS",
        "must be more than twice HYPERION_WORKER_HEARTBEAT_SECONDS, or a live job is requeued",
    ))
}

fn default_worker_id() -> String {
    let host = optional("HOSTNAME")
        .ok()
        .flatten()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .map(|name| name.trim().to_owned())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "worker".to_owned());
    format!("{host}-{}", std::process::id())
}

fn parse_kinds(value: &str) -> Result<Vec<String>, ConfigError> {
    let mut kinds = Vec::new();
    for kind in value
        .split(',')
        .map(str::trim)
        .filter(|kind| !kind.is_empty())
    {
        if !ALL_KINDS.contains(&kind) {
            return Err(ConfigError::new(
                "HYPERION_WORKER_KINDS",
                "names a kind the worker does not know",
            ));
        }
        if !kinds.iter().any(|known| known == kind) {
            kinds.push(kind.to_owned());
        }
    }
    if kinds.is_empty() {
        return Err(ConfigError::new(
            "HYPERION_WORKER_KINDS",
            "must name at least one job kind",
        ));
    }
    Ok(kinds)
}

fn data_directory() -> Result<PathBuf, ConfigError> {
    Ok(match optional("HYPERION_DATA_DIR")? {
        Some(value) => PathBuf::from(value),
        None => PathBuf::from(DEFAULT_DATA_DIR),
    })
}

fn key_error(error: KeyError) -> ConfigError {
    ConfigError::with("HYPERION_ENCRYPTION_KEY", error.to_string())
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

fn bounded(name: &'static str, value: &str, min: i32, max: i32) -> Result<i32, ConfigError> {
    let parsed = value
        .parse::<i32>()
        .map_err(|_| ConfigError::new(name, "is not a whole number"))?;
    if parsed < min || parsed > max {
        return Err(ConfigError::new(name, "is outside its allowed range"));
    }
    Ok(parsed)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn debug_output_hides_the_key_and_the_database_password() {
        let mut config = WorkerConfig::for_test("postgres://app:s3cret@db:5432/hyperion");
        config.encryption_key = b"0123456789abcdef0123456789abcdef".to_vec();
        let text = format!("{config:?}");
        assert!(!text.contains("s3cret"), "{text}");
        assert!(!text.contains("0123456789abcdef"), "{text}");
        assert!(!text.contains("48, 49, 50"), "{text}");
        assert!(
            text.contains("postgres://app:***@db:5432/hyperion"),
            "{text}"
        );
    }

    #[test]
    fn a_heartbeat_too_slow_for_the_stale_window_is_refused() {
        assert!(check_lease_timing(30, 300).is_ok());
        assert!(
            check_lease_timing(150, 300).is_err(),
            "half of it is not enough"
        );
        assert!(check_lease_timing(200, 300).is_err());
    }

    #[test]
    fn kinds_must_be_known_and_not_empty() {
        assert_eq!(parse_kinds("eval_run, webhook").unwrap().len(), 2);
        assert!(parse_kinds("eval_run,nope").is_err());
        assert!(parse_kinds(" , ").is_err());
    }
}

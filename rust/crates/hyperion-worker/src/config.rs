//! What a worker process reads from the environment, parsed once at startup.
//!
//! Every variable is documented in `docs/configuration.md`. An invalid value stops the process
//! with a message naming the variable, never echoing its value.

use std::time::Duration;

use hyperion_core::config::{self, Lookup};
use hyperion_db::crypto::{KeyError, load_key};
use hyperion_providers::{AlertEndpoints, EgressPolicy};

pub use hyperion_core::config::ConfigError;

/// The job kinds the worker knows. `kinds` in the config narrows this list.
pub const ALL_KINDS: [&str; 7] = [
    "eval_run",
    "redteam_scan",
    "online_eval",
    "webhook",
    "alert_delivery",
    "judge_calibrate",
    "trace_export",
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
    /// `HYPERION_TRACE_EXPORT_LAG_SECONDS`: how long after a window ends before it is exported,
    /// so a transaction that started inside the window can still commit. Default 900.
    pub trace_export_lag_seconds: u64,
    /// `HYPERION_ALLOW_PRIVATE_NETWORKS`: whether targets, judges and webhooks may reach private
    /// addresses. `HYPERION_STRICT_EGRESS` is the deprecated inverse.
    pub egress: EgressPolicy,
    /// `HYPERION_ENCRYPTION_KEY`, or `HYPERION_DATA_DIR/encryption.key`. A worker never creates a
    /// key: it must read the one the server wrote, or it decrypts nothing.
    pub encryption_key: Vec<u8>,
    /// `HYPERION_PUBLIC_URL`: the address people reach this instance at, used for the button in a
    /// Slack alert. Without it a delivery carries no link.
    pub public_url: Option<String>,
    /// `HYPERION_SLACK_WEBHOOK_BASE_URLS` and the PagerDuty Events API URLs.
    pub alerts: AlertEndpoints,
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
            .field("trace_export_lag_seconds", &self.trace_export_lag_seconds)
            .field("egress", &self.egress)
            .field("public_url", &self.public_url)
            .field("alerts", &self.alerts)
            .field("encryption_key", &"[redacted]")
            .finish()
    }
}

const DEFAULT_CONCURRENCY: usize = 4;
const DEFAULT_POLL_MS: u64 = 1_000;
const DEFAULT_STALE_SECONDS: i32 = 300;
const DEFAULT_HEARTBEAT_SECONDS: u64 = 30;
const DEFAULT_STOP_TIMEOUT_SECONDS: u64 = 30;
const DEFAULT_RETENTION_DAYS: u64 = 30;
const DEFAULT_TRACE_EXPORT_LAG_SECONDS: u64 = 900;

impl WorkerConfig {
    /// Reads and validates every variable.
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
        let worker_id = config::optional(lookup, "HYPERION_WORKER_ID")?
            .unwrap_or_else(|| default_worker_id(lookup));
        let concurrency =
            config::bounded(lookup, "HYPERION_WORKER_CONCURRENCY", 1_usize, 64_usize)?
                .unwrap_or(DEFAULT_CONCURRENCY);
        let kinds = match config::optional(lookup, "HYPERION_WORKER_KINDS")? {
            None => ALL_KINDS.iter().map(|kind| (*kind).to_owned()).collect(),
            Some(value) => parse_kinds(&value)?,
        };
        let poll_interval = Duration::from_millis(
            config::bounded(lookup, "HYPERION_WORKER_POLL_MS", 10_u64, 60_000_u64)?
                .unwrap_or(DEFAULT_POLL_MS),
        );
        let stale_seconds =
            config::bounded(lookup, "HYPERION_WORKER_STALE_SECONDS", 30_i32, 86_400_i32)?
                .unwrap_or(DEFAULT_STALE_SECONDS);
        let heartbeat_seconds = config::bounded(
            lookup,
            "HYPERION_WORKER_HEARTBEAT_SECONDS",
            5_u64,
            3_600_u64,
        )?
        .unwrap_or(DEFAULT_HEARTBEAT_SECONDS);
        let stop_timeout_seconds = config::bounded(
            lookup,
            "HYPERION_WORKER_STOP_TIMEOUT_SECONDS",
            1_u64,
            600_u64,
        )?
        .unwrap_or(DEFAULT_STOP_TIMEOUT_SECONDS);
        let retention_days =
            config::bounded(lookup, "HYPERION_WORKER_RETENTION_DAYS", 0_u64, 3_650_u64)?
                .unwrap_or(DEFAULT_RETENTION_DAYS);
        let trace_export_lag_seconds = config::bounded(
            lookup,
            "HYPERION_TRACE_EXPORT_LAG_SECONDS",
            0_u64,
            86_400_u64,
        )?
        .unwrap_or(DEFAULT_TRACE_EXPORT_LAG_SECONDS);
        check_lease_timing(heartbeat_seconds, stale_seconds)?;
        let allow_private_networks = egress_setting(lookup)?;
        let max_body_bytes = config::max_body_bytes(lookup)?;
        let encryption_key = load_key(
            config::optional(lookup, "HYPERION_ENCRYPTION_KEY")?.as_deref(),
            &config::data_directory(lookup)?,
            false,
        )
        .map_err(key_error)?;
        let public_url = config::public_url(lookup)?;
        let alerts = AlertEndpoints::from_lookup(lookup)?;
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
            trace_export_lag_seconds,
            egress: EgressPolicy {
                allow_private_networks,
                max_body_bytes,
            },
            encryption_key,
            public_url,
            alerts,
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
            trace_export_lag_seconds: DEFAULT_TRACE_EXPORT_LAG_SECONDS,
            egress: EgressPolicy::default(),
            encryption_key: vec![7_u8; 32],
            public_url: Some("https://hyperion.test".to_owned()),
            alerts: AlertEndpoints::default(),
        }
    }
}

/// `HYPERION_ALLOW_PRIVATE_NETWORKS` is the setting; `HYPERION_STRICT_EGRESS` is the inverse an
/// existing install may still set. The two must agree, and the deprecated one warns once.
fn egress_setting(lookup: Lookup<'_>) -> Result<bool, ConfigError> {
    let strict = config::boolean(lookup, "HYPERION_STRICT_EGRESS")?;
    let allow = config::boolean(lookup, "HYPERION_ALLOW_PRIVATE_NETWORKS")?;
    match (allow, strict) {
        (Some(allow), Some(strict)) => {
            if allow == strict {
                return Err(ConfigError::with(
                    "HYPERION_STRICT_EGRESS",
                    "must be the inverse of HYPERION_ALLOW_PRIVATE_NETWORKS when both are set",
                ));
            }
            Ok(allow)
        }
        (Some(allow), None) => Ok(allow),
        (None, Some(strict)) => {
            tracing::warn!(
                variable = "HYPERION_STRICT_EGRESS",
                replacement = "HYPERION_ALLOW_PRIVATE_NETWORKS",
                "deprecated variable; set its replacement instead"
            );
            Ok(!strict)
        }
        (None, None) => Ok(false),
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

fn default_worker_id(lookup: Lookup<'_>) -> String {
    let host = config::optional(lookup, "HOSTNAME")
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

fn process_environment(name: &'static str) -> Result<Option<String>, ConfigError> {
    match std::env::var(name) {
        Ok(value) => Ok(Some(value)),
        Err(std::env::VarError::NotPresent) => Ok(None),
        Err(std::env::VarError::NotUnicode(_)) => Err(ConfigError::new(name, "is not valid UTF-8")),
    }
}

fn key_error(error: KeyError) -> ConfigError {
    ConfigError::with("HYPERION_ENCRYPTION_KEY", error.to_string())
}

#[cfg(test)]
mod tests;

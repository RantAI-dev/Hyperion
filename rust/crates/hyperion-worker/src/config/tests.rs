#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use super::*;

/// A valid 32-byte key, hex. Tests that do not exercise the key file pass it so no test writes
/// `./.hyperion`.
const KEY: &str = "0000000000000000000000000000000000000000000000000000000000000000";

fn base() -> Vec<(&'static str, &'static str)> {
    vec![
        (
            "HYPERION_DATABASE_URL",
            "postgres://app:s3cret@db:5432/hyperion",
        ),
        ("HYPERION_ENCRYPTION_KEY", KEY),
    ]
}

fn parse(overrides: &[(&'static str, &str)]) -> Result<WorkerConfig, ConfigError> {
    let mut environment: BTreeMap<&'static str, String> = base()
        .into_iter()
        .map(|(name, value)| (name, value.to_owned()))
        .collect();
    for (name, value) in overrides {
        environment.insert(name, (*value).to_owned());
    }
    let lookup = |name: &'static str| -> Result<Option<String>, ConfigError> {
        Ok(environment.get(name).cloned())
    };
    WorkerConfig::from_lookup(&lookup)
}

fn lookup<'a, V: AsRef<str> + 'a>(
    environment: &'a BTreeMap<&'static str, V>,
) -> impl Fn(&'static str) -> Result<Option<String>, ConfigError> + 'a {
    move |name| Ok(environment.get(name).map(AsRef::as_ref).map(str::to_owned))
}

#[test]
fn defaults_apply_to_every_unset_variable() {
    let config = parse(&[]).unwrap();
    assert_eq!(
        config.database_url,
        "postgres://app:s3cret@db:5432/hyperion"
    );
    assert!(
        config
            .worker_id
            .ends_with(&format!("-{}", std::process::id())),
        "{}",
        config.worker_id
    );
    assert_eq!(config.concurrency, 4);
    assert_eq!(config.kinds, ALL_KINDS.map(str::to_owned));
    assert_eq!(config.poll_interval, Duration::from_millis(1_000));
    assert_eq!(config.stale_seconds, 300);
    assert_eq!(config.heartbeat_seconds, 30);
    assert_eq!(config.stop_timeout_seconds, 30);
    assert_eq!(config.retention_days, 30);
    assert_eq!(config.trace_export_lag_seconds, 900);
    assert!(!config.egress.allow_private_networks);
    assert_eq!(config.egress.max_body_bytes, 10 * 1024 * 1024);
    assert_eq!(config.encryption_key.len(), 32);
    assert_eq!(config.public_url, None);
    assert_eq!(config.alerts, AlertEndpoints::default());
}

#[test]
fn alert_endpoints_and_the_public_url_are_read_from_the_environment() {
    let config = parse(&[
        ("HYPERION_PUBLIC_URL", "https://hyperion.example.com/"),
        (
            "HYPERION_SLACK_WEBHOOK_BASE_URLS",
            "http://127.0.0.1:8099, https://hooks.slack-gov.com",
        ),
        ("HYPERION_PAGERDUTY_EU_URL", "http://127.0.0.1:8099/eu"),
    ])
    .unwrap();
    assert_eq!(
        config.public_url.as_deref(),
        Some("https://hyperion.example.com")
    );
    assert_eq!(
        config.alerts.slack_base_urls,
        ["http://127.0.0.1:8099", "https://hooks.slack-gov.com"]
    );
    assert_eq!(
        config.alerts.pagerduty_url("eu"),
        "http://127.0.0.1:8099/eu"
    );
    assert_eq!(
        config.alerts.pagerduty_url("us"),
        "https://events.pagerduty.com/v2/enqueue"
    );

    let error = parse(&[("HYPERION_PUBLIC_URL", "ftp://hyperion.example.com")]).unwrap_err();
    assert_eq!(error.variable, "HYPERION_PUBLIC_URL");
    let error = parse(&[("HYPERION_PAGERDUTY_US_URL", "events.pagerduty.com")]).unwrap_err();
    assert_eq!(error.variable, "HYPERION_PAGERDUTY_US_URL");
}

#[test]
fn every_variable_takes_a_valid_value() {
    let data = tempfile::tempdir().unwrap();
    let config = parse(&[
        ("HYPERION_WORKER_ID", "worker-one"),
        ("HYPERION_WORKER_CONCURRENCY", "8"),
        ("HYPERION_WORKER_KINDS", "eval_run, webhook"),
        ("HYPERION_WORKER_POLL_MS", "50"),
        ("HYPERION_WORKER_STALE_SECONDS", "600"),
        ("HYPERION_WORKER_HEARTBEAT_SECONDS", "60"),
        ("HYPERION_WORKER_STOP_TIMEOUT_SECONDS", "10"),
        ("HYPERION_WORKER_RETENTION_DAYS", "0"),
        ("HYPERION_TRACE_EXPORT_LAG_SECONDS", "60"),
        ("HYPERION_ALLOW_PRIVATE_NETWORKS", "true"),
        ("HYPERION_MAX_BODY_BYTES", "2048"),
        ("HYPERION_DATA_DIR", data.path().to_str().unwrap()),
    ])
    .unwrap();
    assert_eq!(config.worker_id, "worker-one");
    assert_eq!(config.concurrency, 8);
    assert_eq!(config.kinds, ["eval_run", "webhook"]);
    assert_eq!(config.poll_interval, Duration::from_millis(50));
    assert_eq!(config.stale_seconds, 600);
    assert_eq!(config.heartbeat_seconds, 60);
    assert_eq!(config.stop_timeout_seconds, 10);
    assert_eq!(config.retention_days, 0);
    assert_eq!(config.trace_export_lag_seconds, 60);
    assert!(config.egress.allow_private_networks);
    assert_eq!(config.egress.max_body_bytes, 2048);
}

#[test]
fn the_database_url_falls_back_to_database_url() {
    let environment = BTreeMap::from([
        ("DATABASE_URL", "postgres://owner:s3cret@db:5432/hyperion"),
        ("HYPERION_ENCRYPTION_KEY", KEY),
    ]);
    let config = WorkerConfig::from_lookup(&lookup(&environment)).unwrap();
    assert_eq!(
        config.database_url,
        "postgres://owner:s3cret@db:5432/hyperion"
    );
}

#[test]
fn a_missing_database_url_names_the_variable() {
    let environment = BTreeMap::from([("HYPERION_ENCRYPTION_KEY", KEY)]);
    let error = WorkerConfig::from_lookup(&lookup(&environment)).unwrap_err();
    assert_eq!(error.variable, "DATABASE_URL");
}

#[test]
fn invalid_booleans_are_refused() {
    for name in ["HYPERION_STRICT_EGRESS", "HYPERION_ALLOW_PRIVATE_NETWORKS"] {
        let error = parse(&[(name, "yes")]).unwrap_err();
        assert_eq!(error.variable, name);
    }
}

#[test]
fn invalid_numbers_are_refused() {
    let cases: [(&'static str, &[&str]); 8] = [
        ("HYPERION_WORKER_CONCURRENCY", &["0", "65", "many"]),
        ("HYPERION_WORKER_POLL_MS", &["9", "60001", "many"]),
        ("HYPERION_WORKER_STALE_SECONDS", &["29", "86401", "many"]),
        ("HYPERION_WORKER_HEARTBEAT_SECONDS", &["4", "3601", "many"]),
        (
            "HYPERION_WORKER_STOP_TIMEOUT_SECONDS",
            &["0", "601", "many"],
        ),
        ("HYPERION_WORKER_RETENTION_DAYS", &["3651", "many"]),
        ("HYPERION_TRACE_EXPORT_LAG_SECONDS", &["86401", "many"]),
        ("HYPERION_MAX_BODY_BYTES", &["1023", "1073741825", "many"]),
    ];
    for (name, values) in cases {
        for &value in values {
            let error = parse(&[(name, value)]).unwrap_err();
            assert_eq!(error.variable, name, "{value}");
        }
    }
}

#[test]
fn kinds_must_be_known_and_not_empty() {
    let config = parse(&[("HYPERION_WORKER_KINDS", "eval_run, webhook")]).unwrap();
    assert_eq!(config.kinds, ["eval_run", "webhook"]);
    let error = parse(&[("HYPERION_WORKER_KINDS", "eval_run,nope")]).unwrap_err();
    assert_eq!(error.variable, "HYPERION_WORKER_KINDS");
    // An empty value counts as unset, which means every kind.
    let config = parse(&[("HYPERION_WORKER_KINDS", "")]).unwrap();
    assert_eq!(config.kinds, ALL_KINDS.map(str::to_owned));
    assert_eq!(parse_kinds("eval_run, eval_run").unwrap(), ["eval_run"]);
    assert!(parse_kinds(" , ").is_err());
}

#[test]
fn a_heartbeat_too_slow_for_the_stale_window_is_refused() {
    let error = parse(&[
        ("HYPERION_WORKER_HEARTBEAT_SECONDS", "150"),
        ("HYPERION_WORKER_STALE_SECONDS", "300"),
    ])
    .unwrap_err();
    assert_eq!(error.variable, "HYPERION_WORKER_STALE_SECONDS");
    // Exactly twice is not enough: a beat at the boundary would race the requeue.
    let error = parse(&[
        ("HYPERION_WORKER_HEARTBEAT_SECONDS", "30"),
        ("HYPERION_WORKER_STALE_SECONDS", "60"),
    ])
    .unwrap_err();
    assert_eq!(error.variable, "HYPERION_WORKER_STALE_SECONDS");
    assert!(check_lease_timing(30, 61).is_ok());
}

#[test]
fn private_networks_are_strict_by_default() {
    assert!(!parse(&[]).unwrap().egress.allow_private_networks);
    assert!(
        !parse(&[("HYPERION_ALLOW_PRIVATE_NETWORKS", "false")])
            .unwrap()
            .egress
            .allow_private_networks
    );
    assert!(
        parse(&[("HYPERION_ALLOW_PRIVATE_NETWORKS", "true")])
            .unwrap()
            .egress
            .allow_private_networks
    );
}

#[test]
fn the_deprecated_strict_setting_is_inverted_and_warns_once() {
    let (config, warnings) =
        with_warnings(|| parse(&[("HYPERION_STRICT_EGRESS", "true")]).unwrap());
    assert!(!config.egress.allow_private_networks);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
    assert!(
        warnings[0].contains("HYPERION_STRICT_EGRESS"),
        "{warnings:?}"
    );
    assert!(
        warnings[0].contains("HYPERION_ALLOW_PRIVATE_NETWORKS"),
        "{warnings:?}"
    );

    let (config, warnings) =
        with_warnings(|| parse(&[("HYPERION_STRICT_EGRESS", "false")]).unwrap());
    assert!(config.egress.allow_private_networks);
    assert_eq!(warnings.len(), 1, "{warnings:?}");
}

#[test]
fn both_egress_settings_must_agree() {
    let (config, warnings) = with_warnings(|| {
        parse(&[
            ("HYPERION_STRICT_EGRESS", "false"),
            ("HYPERION_ALLOW_PRIVATE_NETWORKS", "true"),
        ])
        .unwrap()
    });
    assert!(config.egress.allow_private_networks);
    assert!(warnings.is_empty(), "{warnings:?}");

    let (config, warnings) = with_warnings(|| {
        parse(&[
            ("HYPERION_STRICT_EGRESS", "true"),
            ("HYPERION_ALLOW_PRIVATE_NETWORKS", "false"),
        ])
        .unwrap()
    });
    assert!(!config.egress.allow_private_networks);
    assert!(warnings.is_empty(), "{warnings:?}");

    for (strict, allow) in [("true", "true"), ("false", "false")] {
        let error = parse(&[
            ("HYPERION_STRICT_EGRESS", strict),
            ("HYPERION_ALLOW_PRIVATE_NETWORKS", allow),
        ])
        .unwrap_err();
        assert_eq!(error.variable, "HYPERION_STRICT_EGRESS");
        assert!(
            error.reason.contains("HYPERION_ALLOW_PRIVATE_NETWORKS"),
            "{error}"
        );
    }
}

#[test]
fn link_local_and_cloud_metadata_addresses_stay_refused() {
    for allow_private_networks in [false, true] {
        let policy = EgressPolicy {
            allow_private_networks,
            max_body_bytes: 1024,
        };
        for url in [
            "http://169.254.169.254/latest/meta-data",
            "http://[fe80::1]/",
            "http://[fd00:ec2::254]/",
            "http://100.100.100.200/",
            "http://[::ffff:169.254.1.1]/",
        ] {
            assert!(
                policy.check_url(url).is_err(),
                "{url} must stay refused when allow_private_networks={allow_private_networks}"
            );
        }
    }
}

#[test]
fn an_invalid_encryption_key_is_refused() {
    let error = parse(&[("HYPERION_ENCRYPTION_KEY", "not-a-key")]).unwrap_err();
    assert_eq!(error.variable, "HYPERION_ENCRYPTION_KEY");
}

#[test]
fn a_worker_reads_the_key_file_the_server_wrote() {
    let data = tempfile::tempdir().unwrap();
    std::fs::write(data.path().join(hyperion_db::crypto::KEY_FILE), KEY).unwrap();
    let environment = BTreeMap::from([
        (
            "HYPERION_DATABASE_URL",
            "postgres://app:s3cret@db:5432/hyperion",
        ),
        ("HYPERION_DATA_DIR", data.path().to_str().unwrap()),
    ]);
    let config = WorkerConfig::from_lookup(&lookup(&environment)).unwrap();
    assert_eq!(config.encryption_key.len(), 32);
}

#[test]
fn a_worker_without_a_key_refuses_to_start() {
    let data = tempfile::tempdir().unwrap();
    let environment = BTreeMap::from([
        (
            "HYPERION_DATABASE_URL",
            "postgres://app:s3cret@db:5432/hyperion",
        ),
        ("HYPERION_DATA_DIR", data.path().to_str().unwrap()),
    ]);
    let error = WorkerConfig::from_lookup(&lookup(&environment)).unwrap_err();
    assert_eq!(error.variable, "HYPERION_ENCRYPTION_KEY");
}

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

/// Runs `run` with a subscriber that collects the fields of every warn event, so a test can prove
/// the one deprecation warning names both variables without a global subscriber.
fn with_warnings<T>(run: impl FnOnce() -> T) -> (T, Vec<String>) {
    let log = Arc::new(Mutex::new(Vec::new()));
    let subscriber = CaptureWarnings(Arc::clone(&log));
    let value = tracing::subscriber::with_default(subscriber, run);
    let warnings = log.lock().map(|lines| lines.clone()).unwrap_or_default();
    (value, warnings)
}

struct CaptureWarnings(Arc<Mutex<Vec<String>>>);

impl tracing::Subscriber for CaptureWarnings {
    fn enabled(&self, metadata: &tracing::Metadata<'_>) -> bool {
        *metadata.level() == tracing::Level::WARN
    }

    fn new_span(&self, _: &tracing::span::Attributes<'_>) -> tracing::span::Id {
        tracing::span::Id::from_u64(1)
    }

    fn record(&self, _: &tracing::span::Id, _: &tracing::span::Record<'_>) {}

    fn record_follows_from(&self, _: &tracing::span::Id, _: &tracing::span::Id) {}

    fn event(&self, event: &tracing::Event<'_>) {
        let mut fields = Fields::default();
        event.record(&mut fields);
        if let Ok(mut lines) = self.0.lock() {
            lines.push(fields.0.join(" "));
        }
    }

    fn enter(&self, _: &tracing::span::Id) {}

    fn exit(&self, _: &tracing::span::Id) {}
}

#[derive(Default)]
struct Fields(Vec<String>);

impl tracing::field::Visit for Fields {
    fn record_str(&mut self, _: &tracing::field::Field, value: &str) {
        self.0.push(value.to_owned());
    }

    fn record_debug(&mut self, _: &tracing::field::Field, value: &dyn std::fmt::Debug) {
        self.0.push(format!("{value:?}"));
    }
}

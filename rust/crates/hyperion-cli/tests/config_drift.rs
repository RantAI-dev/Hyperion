#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! `docs/configuration.md` is the operator's list. This test parses both configs with a source
//! that records every name they ask for, then compares that set with the `HYPERION_*` names in the
//! documentation's tables. A variable added to one and not the other fails here.

use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet};

use hyperion_api::ApiConfig;
use hyperion_worker::WorkerConfig;

const DOCUMENTATION: &str = include_str!("../../../../docs/configuration.md");

/// Names a table mentions but the binary never reads.
const EXEMPT: [&str; 2] = [
    // `cargo test` reads the test server; the binary does not.
    "HYPERION_TEST_DATABASE_URL",
    // The compose file's host port, not a binary setting.
    "HYPERION_PORT",
];

/// A complete valid environment, so no early return hides a variable later in the parse.
fn environment(directory: &str) -> BTreeMap<&'static str, String> {
    [
        (
            "HYPERION_DATABASE_URL",
            "postgres://app:s3cret@db:5432/hyperion",
        ),
        (
            "HYPERION_ENCRYPTION_KEY",
            "0000000000000000000000000000000000000000000000000000000000000000",
        ),
        ("HYPERION_DATA_DIR", directory),
        ("HYPERION_LISTEN", "127.0.0.1:18080"),
        ("HYPERION_PUBLIC_URL", "http://localhost:18080"),
        ("HYPERION_OPEN_SIGNUP", "false"),
        ("HYPERION_TRUST_PROXY", "false"),
        ("HYPERION_COOKIE_SECURE", "true"),
        ("HYPERION_WEB_DIR", directory),
        ("HYPERION_EMBED_DIR", directory),
        ("HYPERION_MAX_BODY_BYTES", "4096"),
        ("HYPERION_GUARD_MAX_TEXT_BYTES", "1024"),
        ("HYPERION_ALLOW_INSECURE_WEBHOOKS", "false"),
        ("HYPERION_ALLOW_PRIVATE_NETWORKS", "false"),
        ("HYPERION_WORKER_ID", "drift-worker"),
        ("HYPERION_WORKER_CONCURRENCY", "2"),
        ("HYPERION_WORKER_KINDS", "eval_run"),
        ("HYPERION_WORKER_POLL_MS", "100"),
        ("HYPERION_WORKER_STALE_SECONDS", "300"),
        ("HYPERION_WORKER_HEARTBEAT_SECONDS", "30"),
        ("HYPERION_WORKER_STOP_TIMEOUT_SECONDS", "5"),
        ("HYPERION_WORKER_RETENTION_DAYS", "7"),
    ]
    .into_iter()
    .map(|(name, value)| (name, value.to_owned()))
    .collect()
}

/// Every `HYPERION_*` token in a documentation table row.
fn documented_names(documentation: &str) -> BTreeSet<&str> {
    documentation
        .lines()
        .filter(|line| line.trim_start().starts_with('|'))
        .flat_map(|line| {
            line.split(|character: char| {
                !(character.is_ascii_uppercase() || character.is_ascii_digit() || character == '_')
            })
        })
        .filter(|token| token.starts_with("HYPERION_") && token.len() > "HYPERION_".len())
        .collect()
}

#[test]
fn documentation_lists_exactly_the_variables_the_code_reads() {
    let directory = tempfile::tempdir().unwrap();
    let read = RefCell::new(BTreeSet::<&'static str>::new());
    let environment = environment(directory.path().to_str().unwrap());
    {
        let lookup = |name: &'static str| -> Result<Option<String>, hyperion_api::ConfigError> {
            read.borrow_mut().insert(name);
            Ok(environment.get(name).cloned())
        };
        ApiConfig::from_lookup(&lookup).expect("the server environment is valid");
        WorkerConfig::from_lookup(&lookup).expect("the worker environment is valid");
    }

    let read: BTreeSet<&str> = read
        .into_inner()
        .into_iter()
        .filter(|name| name.starts_with("HYPERION_"))
        .collect();
    let documented: BTreeSet<&str> = documented_names(DOCUMENTATION)
        .into_iter()
        .filter(|name| !EXEMPT.contains(name))
        .collect();

    assert_eq!(
        read, documented,
        "docs/configuration.md and the configs have drifted apart"
    );
}

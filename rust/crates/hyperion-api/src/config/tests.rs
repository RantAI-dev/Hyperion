#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use super::*;

/// A temporary directory removed when the test ends. This crate's tests do not depend on
/// `tempfile`, so the protected lockfile stays untouched.
struct TestDirectory(PathBuf);

impl TestDirectory {
    fn new() -> Self {
        let path =
            std::env::temp_dir().join(format!("hyperion-api-config-{}", uuid::Uuid::now_v7()));
        std::fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TestDirectory {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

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

fn parse(overrides: &[(&'static str, &str)]) -> Result<ApiConfig, ConfigError> {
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
    ApiConfig::from_lookup(&lookup)
}

#[test]
fn defaults_apply_to_every_unset_variable() {
    let config = parse(&[]).unwrap();
    assert_eq!(
        config.database_url,
        "postgres://app:s3cret@db:5432/hyperion"
    );
    assert_eq!(config.listen.to_string(), "0.0.0.0:8080");
    assert_eq!(config.public_url, None);
    assert_eq!(config.encryption_key.len(), 32);
    assert!(!config.open_signup);
    assert!(!config.trust_proxy);
    assert!(config.cookie_secure);
    assert_eq!(config.web_dir, None);
    assert_eq!(config.embed_dir, None);
    assert_eq!(config.max_body_bytes, 10 * 1024 * 1024);
    assert_eq!(config.max_guard_text_bytes, 65_536);
    assert!(!config.allow_insecure_webhooks);
    assert!(!config.allow_private_networks);
}

#[test]
fn every_variable_takes_a_valid_value() {
    let web = TestDirectory::new();
    let embed = TestDirectory::new();
    let data = TestDirectory::new();
    let config = parse(&[
        ("HYPERION_LISTEN", "127.0.0.1:9090"),
        ("HYPERION_PUBLIC_URL", "https://hyperion.example.com"),
        ("HYPERION_OPEN_SIGNUP", "true"),
        ("HYPERION_TRUST_PROXY", "true"),
        ("HYPERION_COOKIE_SECURE", "false"),
        ("HYPERION_WEB_DIR", web.path().to_str().unwrap()),
        ("HYPERION_EMBED_DIR", embed.path().to_str().unwrap()),
        ("HYPERION_MAX_BODY_BYTES", "2048"),
        ("HYPERION_GUARD_MAX_TEXT_BYTES", "1024"),
        ("HYPERION_ALLOW_INSECURE_WEBHOOKS", "true"),
        ("HYPERION_ALLOW_PRIVATE_NETWORKS", "true"),
        ("HYPERION_DATA_DIR", data.path().to_str().unwrap()),
    ])
    .unwrap();
    assert_eq!(config.listen.to_string(), "127.0.0.1:9090");
    assert_eq!(
        config.public_url.as_deref(),
        Some("https://hyperion.example.com")
    );
    assert!(config.open_signup);
    assert!(config.trust_proxy);
    assert!(!config.cookie_secure);
    assert_eq!(config.web_dir.as_deref(), Some(web.path()));
    assert_eq!(config.embed_dir.as_deref(), Some(embed.path()));
    assert_eq!(config.max_body_bytes, 2048);
    assert_eq!(config.max_guard_text_bytes, 1024);
    assert!(config.allow_insecure_webhooks);
    assert!(config.allow_private_networks);
}

#[test]
fn the_database_url_falls_back_to_database_url() {
    let environment = BTreeMap::from([
        ("DATABASE_URL", "postgres://owner:s3cret@db:5432/hyperion"),
        ("HYPERION_ENCRYPTION_KEY", KEY),
    ]);
    let lookup = |name: &'static str| -> Result<Option<String>, ConfigError> {
        Ok(environment.get(name).map(|value| (*value).to_owned()))
    };
    let config = ApiConfig::from_lookup(&lookup).unwrap();
    assert_eq!(
        config.database_url,
        "postgres://owner:s3cret@db:5432/hyperion"
    );
}

#[test]
fn a_missing_database_url_names_the_variable() {
    let environment = BTreeMap::from([("HYPERION_ENCRYPTION_KEY", KEY)]);
    let lookup = |name: &'static str| -> Result<Option<String>, ConfigError> {
        Ok(environment.get(name).map(|value| (*value).to_owned()))
    };
    let error = ApiConfig::from_lookup(&lookup).unwrap_err();
    assert_eq!(error.variable, "DATABASE_URL");
}

#[test]
fn a_generated_key_is_written_into_the_data_directory() {
    let data = TestDirectory::new();
    let environment = BTreeMap::from([
        (
            "HYPERION_DATABASE_URL",
            "postgres://app:s3cret@db:5432/hyperion",
        ),
        ("HYPERION_DATA_DIR", data.path().to_str().unwrap()),
    ]);
    let lookup = |name: &'static str| -> Result<Option<String>, ConfigError> {
        Ok(environment.get(name).map(|value| (*value).to_owned()))
    };
    let config = ApiConfig::from_lookup(&lookup).unwrap();
    assert_eq!(config.encryption_key.len(), 32);
    assert!(data.path().join(hyperion_db::crypto::KEY_FILE).is_file());
}

#[test]
fn the_data_directory_defaults_next_to_the_process() {
    let lookup = |_: &'static str| -> Result<Option<String>, ConfigError> { Ok(None) };
    assert_eq!(
        config::data_directory(&lookup).unwrap(),
        PathBuf::from("./.hyperion")
    );
}

#[test]
fn invalid_booleans_are_refused() {
    for name in [
        "HYPERION_OPEN_SIGNUP",
        "HYPERION_TRUST_PROXY",
        "HYPERION_COOKIE_SECURE",
        "HYPERION_ALLOW_INSECURE_WEBHOOKS",
        "HYPERION_ALLOW_PRIVATE_NETWORKS",
    ] {
        let error = parse(&[(name, "yes")]).unwrap_err();
        assert_eq!(error.variable, name);
    }
}

#[test]
fn invalid_numbers_are_refused() {
    let cases: [(&'static str, &[&str]); 2] = [
        (
            "HYPERION_MAX_BODY_BYTES",
            &["0", "1023", "1073741825", "ten"],
        ),
        ("HYPERION_GUARD_MAX_TEXT_BYTES", &["0", "104857601", "ten"]),
    ];
    for (name, values) in cases {
        for &value in values {
            let error = parse(&[(name, value)]).unwrap_err();
            assert_eq!(error.variable, name, "{value}");
        }
    }
}

#[test]
fn an_invalid_listen_address_is_refused() {
    let error = parse(&[("HYPERION_LISTEN", "not-an-address")]).unwrap_err();
    assert_eq!(error.variable, "HYPERION_LISTEN");
}

#[test]
fn a_public_url_must_be_http_or_https() {
    let error = parse(&[("HYPERION_PUBLIC_URL", "ftp://hyperion.example.com")]).unwrap_err();
    assert_eq!(error.variable, "HYPERION_PUBLIC_URL");
}

#[test]
fn an_invalid_encryption_key_is_refused() {
    let error = parse(&[("HYPERION_ENCRYPTION_KEY", "not-a-key")]).unwrap_err();
    assert_eq!(error.variable, "HYPERION_ENCRYPTION_KEY");
}

#[test]
fn a_web_or_embed_directory_must_exist() {
    let root = TestDirectory::new();
    let file = root.path().join("not-a-directory");
    std::fs::write(&file, b"x").unwrap();
    let value = file.to_str().unwrap();
    for name in ["HYPERION_WEB_DIR", "HYPERION_EMBED_DIR"] {
        let error = parse(&[(name, value)]).unwrap_err();
        assert_eq!(error.variable, name);
    }
}

#[test]
fn an_installed_release_finds_its_web_app_beside_the_binary() {
    let root = TestDirectory::new();
    let exe = root.path().join("bin").join("hyperion");
    std::fs::create_dir_all(exe.parent().unwrap()).unwrap();
    std::fs::write(&exe, b"").unwrap();
    assert_eq!(super::installed_directory(Some(&exe), "web"), None);

    let web = root.path().join("share").join("hyperion").join("web");
    std::fs::create_dir_all(&web).unwrap();
    assert_eq!(super::installed_directory(Some(&exe), "web"), Some(web));
    assert_eq!(super::installed_directory(Some(&exe), "embed"), None);
    assert_eq!(super::installed_directory(None, "web"), None);
}

#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! End to end: the built binary against a wiremock target, through `eval run`, `gate` and
//! `suite validate`.
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::json;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn suite_yaml(base_url: &str) -> String {
    format!(
        r#"version: 1
key: support-bot
name: Support bot
target:
  kind: openai
  baseUrl: "{base_url}/v1"
  model: gpt-4o-mini
  apiKey: test-key
cases:
  - key: refund-policy
    policy: required
    input: How do I get a refund?
    assert:
      - type: icontains
        value: refund
"#
    )
}

fn write_suite(dir: &Path, base_url: &str) -> PathBuf {
    let path = dir.join("support.suite.yaml");
    std::fs::write(&path, suite_yaml(base_url)).unwrap();
    path
}

/// Mounts an OpenAI-compatible target answering with `content`.
async fn mock_target(server: &MockServer, content: &str) {
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": "gpt-4o-mini",
            "choices": [{"message": {"content": content}}],
            "usage": {"prompt_tokens": 12, "completion_tokens": 8}
        })))
        .mount(server)
        .await;
}

fn hyperion() -> Command {
    Command::new(env!("CARGO_BIN_EXE_hyperion"))
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).into_owned()
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[tokio::test]
async fn a_passing_suite_exits_zero_and_writes_junit() {
    let server = MockServer::start().await;
    mock_target(&server, "Refund within 14 days.").await;
    let dir = tempfile::tempdir().unwrap();
    let suite = write_suite(dir.path(), &server.uri());
    let junit = dir.path().join("junit.xml");
    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--gate")
        .arg("--junit")
        .arg(&junit)
        .arg("--cache-dir")
        .arg(dir.path().join("cache"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("gate: passed"),
        "{}",
        stdout(&output)
    );
    let xml = std::fs::read_to_string(&junit).unwrap();
    assert!(xml.contains("<testsuite name=\"support-bot\""), "{xml}");
    assert!(xml.contains("name=\"refund-policy\""), "{xml}");
    assert!(!xml.contains("<failure"), "{xml}");
}

#[tokio::test]
async fn a_failing_assertion_fails_the_gate_and_writes_the_failure() {
    let server = MockServer::start().await;
    mock_target(&server, "Your order shipped.").await;
    let dir = tempfile::tempdir().unwrap();
    let suite = write_suite(dir.path(), &server.uri());
    let junit = dir.path().join("junit.xml");
    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--gate")
        .arg("--junit")
        .arg(&junit)
        .arg("--cache-dir")
        .arg(dir.path().join("cache"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("gate: failed"),
        "{}",
        stdout(&output)
    );
    let xml = std::fs::read_to_string(&junit).unwrap();
    assert!(xml.contains("<failure"), "{xml}");
    assert!(xml.contains("icontains"), "{xml}");
}

#[tokio::test]
async fn gate_re_evaluates_a_saved_report() {
    let server = MockServer::start().await;
    mock_target(&server, "Your order shipped.").await;
    let dir = tempfile::tempdir().unwrap();
    let suite = write_suite(dir.path(), &server.uri());
    let report = dir.path().join("report.json");
    // Without --gate a failing case is reported, not fatal.
    let run = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--out")
        .arg(&report)
        .arg("--cache-dir")
        .arg(dir.path().join("cache"))
        .output()
        .unwrap();
    assert_eq!(run.status.code(), Some(0), "{}", stderr(&run));

    let gate = hyperion().arg("gate").arg(&report).output().unwrap();
    assert_eq!(gate.status.code(), Some(1), "{}", stderr(&gate));
    assert!(stdout(&gate).contains("gate: failed"), "{}", stdout(&gate));
    assert!(
        stdout(&gate).contains("required_case_failed"),
        "{}",
        stdout(&gate)
    );

    // A higher threshold than the run reached fails too.
    let strict = hyperion()
        .arg("gate")
        .arg(&report)
        .arg("--min-pass-rate")
        .arg("0.99")
        .output()
        .unwrap();
    assert_eq!(strict.status.code(), Some(1), "{}", stderr(&strict));
}

#[test]
fn a_missing_suite_file_is_a_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(dir.path().join("nope.suite.yaml"))
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
}

#[test]
fn suite_validate_reports_each_bad_file() {
    let dir = tempfile::tempdir().unwrap();
    let good = dir.path().join("good.suite.yaml");
    std::fs::write(&good, suite_yaml("http://127.0.0.1:1")).unwrap();
    let bad = dir.path().join("bad.suite.yaml");
    std::fs::write(&bad, "version: 1\nkey: Bad Key\nname: Bad\ncases: []\n").unwrap();

    let output = hyperion()
        .arg("suite")
        .arg("validate")
        .arg(&good)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("ok (1 case(s))"),
        "{}",
        stdout(&output)
    );

    let output = hyperion()
        .arg("suite")
        .arg("validate")
        .arg(&good)
        .arg(&bad)
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("/key"), "{}", stderr(&output));
}

#[test]
fn help_and_a_bad_flag_follow_clap() {
    let output = hyperion().arg("--help").output().unwrap();
    assert_eq!(output.status.code(), Some(0));
    assert!(stdout(&output).contains("eval"));
    let output = hyperion().arg("nonsense").output().unwrap();
    assert_eq!(output.status.code(), Some(2));
}

#[tokio::test]
async fn a_target_that_errors_is_a_run_error_and_a_report_is_still_written() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .respond_with(ResponseTemplate::new(500).set_body_string("upstream broke"))
        .mount(&server)
        .await;
    let dir = tempfile::tempdir().unwrap();
    let suite = write_suite(dir.path(), &server.uri());
    let report = dir.path().join("report.json");
    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--out")
        .arg(&report)
        .arg("--cache-dir")
        .arg(dir.path().join("cache"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(saved["status"], "failed");
    assert_eq!(saved["summary"]["errors"], 1);
}

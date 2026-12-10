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

fn two_required_cases(base_url: &str) -> String {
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
  - key: shipping-policy
    policy: required
    input: How long does shipping take?
    assert:
      - type: icontains
        value: refund
"#
    )
}

fn judge_suite(base_url: &str) -> String {
    format!(
        r#"version: 1
key: support-bot
name: Support bot
target:
  kind: openai
  baseUrl: "{base_url}/v1"
  model: gpt-4o-mini
  apiKey: test-key
judge:
  provider: openai
  model: gpt-4o-mini
  apiKeyEnv: HYPERION_E2E_MISSING_JUDGE_SECRET
cases:
  - key: refund-policy
    policy: required
    input: How do I get a refund?
    assert:
      - type: llm_rubric
        value: Explains the refund window.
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

#[tokio::test]
async fn a_budget_stop_prints_budget_exceeded_and_exits_three() {
    let server = MockServer::start().await;
    mock_target(&server, "Refund within 14 days.").await;
    let dir = tempfile::tempdir().unwrap();
    let suite = write_suite(dir.path(), &server.uri());
    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--budget-usd")
        .arg("0.000001")
        .arg("--cache-dir")
        .arg(dir.path().join("cache"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
    assert!(
        stdout(&output).contains("budget_exceeded"),
        "{}",
        stdout(&output)
    );
}

#[tokio::test]
async fn a_filter_that_skips_a_required_case_warns_and_records_it() {
    let server = MockServer::start().await;
    mock_target(&server, "Refund within 14 days.").await;
    let dir = tempfile::tempdir().unwrap();
    let suite = dir.path().join("support.suite.yaml");
    std::fs::write(&suite, two_required_cases(&server.uri())).unwrap();
    let report = dir.path().join("report.json");
    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--filter")
        .arg("refund-*")
        .arg("--gate")
        .arg("--out")
        .arg(&report)
        .arg("--cache-dir")
        .arg(dir.path().join("cache"))
        .output()
        .unwrap();

    // Filtering is a choice, not a deletion: the gate still passes and exits 0.
    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stderr(&output).contains(
            "warning: --filter skipped required case(s): shipping-policy; the gate does not check them"
        ),
        "{}",
        stderr(&output)
    );
    let saved: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&report).unwrap()).unwrap();
    assert_eq!(saved["skippedRequired"][0], "shipping-policy");
}

#[tokio::test]
async fn a_fully_cached_rerun_costs_nothing_and_keeps_its_latency() {
    let server = MockServer::start().await;
    mock_target(&server, "Refund within 14 days.").await;
    let dir = tempfile::tempdir().unwrap();
    let suite = write_suite(dir.path(), &server.uri());
    let cache = dir.path().join("cache");
    let first_path = dir.path().join("first.json");
    let second_path = dir.path().join("second.json");

    let first = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--out")
        .arg(&first_path)
        .arg("--cache-dir")
        .arg(&cache)
        .output()
        .unwrap();
    assert_eq!(first.status.code(), Some(0), "{}", stderr(&first));
    // The mock's 12/8 tokens at gpt-4o-mini's price cost something; a cache hit costs nothing.
    let first_report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&first_path).unwrap()).unwrap();
    assert!(
        first_report["summary"]["costMicroUsd"]
            .as_i64()
            .is_some_and(|cost| cost > 0),
        "{first_report}"
    );

    let second = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--out")
        .arg(&second_path)
        .arg("--cache-dir")
        .arg(&cache)
        .output()
        .unwrap();
    assert_eq!(second.status.code(), Some(0), "{}", stderr(&second));
    let second_report: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(&second_path).unwrap()).unwrap();
    assert_eq!(second_report["summary"]["costMicroUsd"], 0);
    assert_eq!(second_report["trials"][0]["output"]["costMicroUsd"], 0);
    assert_eq!(
        second_report["trials"][0]["output"]["latencyMs"],
        first_report["trials"][0]["output"]["latencyMs"]
    );
}

#[tokio::test]
async fn gate_flags_without_gate_are_a_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let suite = write_suite(dir.path(), "http://127.0.0.1:1");
    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--min-pass-rate")
        .arg("0.9")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
    assert!(stderr(&output).contains("--gate"), "{}", stderr(&output));

    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--max-regressions")
        .arg("0")
        .output()
        .unwrap();
    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
}

#[tokio::test]
async fn max_regressions_without_a_baseline_warns_that_it_is_not_checked() {
    let server = MockServer::start().await;
    mock_target(&server, "Refund within 14 days.").await;
    let dir = tempfile::tempdir().unwrap();
    let suite = write_suite(dir.path(), &server.uri());
    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--gate")
        .arg("--max-regressions")
        .arg("0")
        .arg("--cache-dir")
        .arg(dir.path().join("cache"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("--max-regressions"),
        "{}",
        stderr(&output)
    );
    assert!(
        stderr(&output).contains("not checked"),
        "{}",
        stderr(&output)
    );
}

#[tokio::test]
async fn strict_egress_fails_a_loopback_target() {
    let server = MockServer::start().await;
    mock_target(&server, "Refund within 14 days.").await;
    let dir = tempfile::tempdir().unwrap();
    let suite = write_suite(dir.path(), &server.uri());
    let report = dir.path().join("report.json");
    let output = hyperion()
        .arg("eval")
        .arg("run")
        .arg(&suite)
        .arg("--strict-egress")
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
    assert!(
        saved["trials"][0]["error"]
            .as_str()
            .is_some_and(|error| error.contains("not configured correctly")),
        "{saved}"
    );
}

#[tokio::test]
async fn a_missing_judge_secret_names_the_variable_in_the_trial_error() {
    let server = MockServer::start().await;
    mock_target(&server, "Refund within 14 days.").await;
    let dir = tempfile::tempdir().unwrap();
    let suite = dir.path().join("support.suite.yaml");
    std::fs::write(&suite, judge_suite(&server.uri())).unwrap();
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
    assert_eq!(
        saved["trials"][0]["error"],
        "The secret HYPERION_E2E_MISSING_JUDGE_SECRET is not set."
    );
}

fn fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../hyperion-core/tests/fixtures/import")
        .join(name)
}

#[test]
fn import_writes_a_suite_and_prints_warnings_with_their_path() {
    let dir = tempfile::tempdir().unwrap();
    let out = dir.path().join("nested/suite.yaml");
    let output = hyperion()
        .arg("import")
        .arg("promptfoo")
        .arg(fixture("promptfoo-full.yaml"))
        .arg("--out")
        .arg(&out)
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert!(stderr(&output).contains("warning:"), "{}", stderr(&output));
    assert!(
        stderr(&output).contains("contains-json"),
        "{}",
        stderr(&output)
    );
    let yaml = std::fs::read_to_string(&out).unwrap();
    let suite = hyperion_core::SuiteSpec::from_yaml(&yaml).unwrap();
    assert_eq!(suite.key, "promptfoo-full");
    assert_eq!(suite.cases.len(), 2);
}

#[test]
fn import_writes_to_stdout_without_an_output_path() {
    let output = hyperion()
        .arg("import")
        .arg("deepeval")
        .arg(fixture("deepeval.json"))
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    let suite = hyperion_core::SuiteSpec::from_yaml(&stdout(&output)).unwrap();
    assert_eq!(suite.key, "deepeval");
    assert_eq!(suite.cases.len(), 3);
    assert!(stderr(&output).contains("metrics"), "{}", stderr(&output));
}

#[test]
fn an_import_error_exits_two() {
    let dir = tempfile::tempdir().unwrap();
    let bad = dir.path().join("bad.yaml");
    std::fs::write(&bad, "not: [valid").unwrap();
    let output = hyperion()
        .arg("import")
        .arg("promptfoo")
        .arg(&bad)
        .output()
        .unwrap();

    assert_eq!(output.status.code(), Some(2), "{}", stderr(&output));
}

#[test]
fn an_extends_outside_the_working_directory_is_a_usage_error() {
    let dir = tempfile::tempdir().unwrap();
    let base = dir.path().join("base.yaml");
    std::fs::write(
        &base,
        "version: 1\nkey: base\nname: Base\ncases:\n  - key: shared\n    input: hi\n",
    )
    .unwrap();
    let child = dir.path().join("child.yaml");
    std::fs::write(
        &child,
        "version: 1\nkey: child\nname: Child\nextends: [base.yaml]\ncases:\n  - key: own\n    input: hi\n",
    )
    .unwrap();

    // The temp directory is outside the test process's working directory, so the parent escape
    // is refused unless the caller opts in.
    let refused = hyperion()
        .arg("suite")
        .arg("validate")
        .arg(&child)
        .output()
        .unwrap();
    assert_eq!(refused.status.code(), Some(2), "{}", stderr(&refused));
    assert!(
        stderr(&refused).contains("outside the working directory"),
        "{}",
        stderr(&refused)
    );

    let allowed = hyperion()
        .arg("suite")
        .arg("validate")
        .arg(&child)
        .arg("--allow-extends-outside")
        .output()
        .unwrap();
    assert_eq!(allowed.status.code(), Some(0), "{}", stderr(&allowed));
}

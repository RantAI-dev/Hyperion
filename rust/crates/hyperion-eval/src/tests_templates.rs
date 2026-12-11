#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! Tests for `template` assertions: expansion through the runner and version recording.
use hyperion_core::{Assertion, AssertionKind};
use wiremock::MockServer;

use crate::observer::NoopObserver;
use crate::runner::Runner;
use crate::tests::{
    JUDGE_MODEL, TARGET_MODEL, assertion, case, llm_judge, mock_completion, openai_target,
    plan_for, prices, suite,
};

fn template(key: &str) -> Assertion {
    assertion(AssertionKind::Template {
        template: key.to_owned(),
        version: None,
        language: None,
    })
}

#[tokio::test]
async fn a_template_assertion_runs_the_underlying_judge_and_records_its_version() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Your refund arrives in 3 days.", 1).await;
    mock_completion(
        &server,
        JUDGE_MODEL,
        "{\"reason\": \"clear\", \"score\": 5}",
        1,
    )
    .await;
    let plan = plan_for(suite(vec![case(
        "refund-policy",
        "How do I get a refund?",
        vec![template("helpfulness")],
    )]));
    let runner = Runner::new(
        openai_target(&server.uri()),
        Some(llm_judge(&server.uri())),
        prices(),
    );
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    assert_eq!(report.trials.len(), 1);
    let score = &report.trials[0].scores[0];
    assert_eq!(score.metric, "helpfulness");
    assert_eq!(score.assertion["type"], "template");
    assert_eq!(score.assertion["template"], "helpfulness");
    assert_eq!(score.assertion["version"], 1);
    assert_eq!(score.assertion["language"], "en");
    assert_eq!(
        report.summary.as_ref().unwrap().template_versions,
        vec![hyperion_core::MetricTemplate {
            metric: "helpfulness".to_owned(),
            template: "helpfulness".to_owned(),
            version: 1,
        }]
    );
    server.verify().await;
}

#[tokio::test]
async fn a_tool_selection_template_without_tool_calls_fails_without_asking_the_judge() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Done.", 1).await;
    // No judge call may arrive: the case made no tool calls.
    mock_completion(&server, JUDGE_MODEL, "{\"reason\": \"x\", \"score\": 5}", 0).await;
    let plan = plan_for(suite(vec![case(
        "order-lookup",
        "Track order ORD-1.",
        vec![template("tool_selection")],
    )]));
    let runner = Runner::new(
        openai_target(&server.uri()),
        Some(llm_judge(&server.uri())),
        prices(),
    );
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let score = &report.trials[0].scores[0];
    assert_eq!(score.metric, "tool_selection");
    assert!(!score.is_passed);
    assert_eq!(score.value, 0.0);
    assert!(
        score
            .reason
            .as_deref()
            .is_some_and(|reason| reason.contains("needs tool calls"))
    );
    server.verify().await;
}

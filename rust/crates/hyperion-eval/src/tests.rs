#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! Tests for the runner, the plan and the report, against wiremock targets and judges.
use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use hyperion_core::{
    Assertion, AssertionKind, CaseInput, CasePolicy, CaseSpec, GateReasonCode, GateSpec, MicroUsd,
    RunStatus, SuiteDefaults, SuiteSpec, TargetOutput,
};
use hyperion_providers::{
    ChatModel, ChatModelConfig, CodeScorer, EgressPolicy, HttpCodeScorer, HttpTargetConfig, Judge,
    LlmJudge, MapSecrets, OpenAiConfig, PriceTable, ProviderError, ResponseMapping, Target,
    TargetConfig, TargetRequest, build_client, build_target,
};
use serde_json::{Value, json};
use wiremock::matchers::{body_partial_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

use crate::observer::{NoopObserver, RunObserver};
use crate::plan::{RunPlan, estimate};
use crate::report::finish;
use crate::runner::{Runner, trial_cost};

pub(crate) const TARGET_MODEL: &str = "gpt-4o-mini";
pub(crate) const JUDGE_MODEL: &str = "gpt-4o";

// ---- fixtures -----------------------------------------------------------------------------------

pub(crate) fn case(key: &str, input: &str, assert: Vec<Assertion>) -> CaseSpec {
    CaseSpec {
        key: key.to_owned(),
        description: None,
        input: Some(CaseInput::Text(input.to_owned())),
        simulate: None,
        attack: None,
        vars: BTreeMap::new(),
        expected: None,
        context: Vec::new(),
        assert,
        tags: Vec::new(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: None,
    }
}

pub(crate) fn suite(cases: Vec<CaseSpec>) -> SuiteSpec {
    SuiteSpec {
        version: 1,
        key: "support-bot".to_owned(),
        name: "Support bot".to_owned(),
        description: None,
        extends: Vec::new(),
        target: None,
        judge: None,
        defaults: SuiteDefaults::default(),
        triggers: Vec::new(),
        opt_outs: BTreeMap::new(),
        cases,
    }
}

pub(crate) fn plan_for(suite: SuiteSpec) -> RunPlan {
    RunPlan {
        suite,
        required_case_keys: BTreeSet::new(),
        trials: None,
        budget_micro_usd: None,
        concurrency: None,
    }
}

pub(crate) fn assertion(kind: AssertionKind) -> Assertion {
    Assertion {
        kind,
        metric: None,
        threshold: None,
        negate: false,
        weight: None,
    }
}

pub(crate) fn icontains(value: &str) -> Assertion {
    assertion(AssertionKind::Icontains {
        value: value.to_owned(),
    })
}

fn rubric(value: &str) -> Assertion {
    assertion(AssertionKind::LlmRubric {
        value: value.to_owned(),
    })
}

pub(crate) fn prices() -> Arc<PriceTable> {
    Arc::new(PriceTable::builtin())
}

fn client() -> reqwest::Client {
    build_client(&EgressPolicy::default()).unwrap()
}

pub(crate) fn openai_target(uri: &str) -> Arc<dyn Target> {
    let config = TargetConfig::Openai(OpenAiConfig {
        base_url: format!("{uri}/v1"),
        model: TARGET_MODEL.to_owned(),
        api_key: "test-key".to_owned(),
        system_prompt: None,
        temperature: None,
        max_tokens: None,
        tools: None,
        extra_body: None,
    });
    build_target(
        &config,
        &MapSecrets::default(),
        client(),
        EgressPolicy::default(),
        prices(),
    )
    .unwrap()
}

fn http_target(uri: &str) -> Arc<dyn Target> {
    let config = TargetConfig::Http(HttpTargetConfig {
        method: "POST".to_owned(),
        url: format!("{uri}/turn"),
        headers: BTreeMap::new(),
        body: Some(json!({"input": "{{ input }}"})),
        response: ResponseMapping {
            text: "/output".to_owned(),
            tool_calls: None,
            context: None,
            tokens_input: None,
            tokens_output: None,
            model: None,
        },
        retry_on_5xx: false,
    });
    build_target(
        &config,
        &MapSecrets::default(),
        client(),
        EgressPolicy::default(),
        prices(),
    )
    .unwrap()
}

pub(crate) fn llm_judge(uri: &str) -> Arc<dyn Judge> {
    let model = ChatModel::new(
        ChatModelConfig {
            provider: "openai".to_owned(),
            model: JUDGE_MODEL.to_owned(),
            base_url: Some(format!("{uri}/v1")),
            api_key: Some("test-key".to_owned()),
            temperature: 0.0,
            max_tokens: 100,
        },
        &MapSecrets::default(),
        client(),
        EgressPolicy::default(),
        prices(),
    )
    .unwrap();
    Arc::new(LlmJudge::new(model))
}

pub(crate) async fn mock_completion(server: &MockServer, model: &str, content: &str, expect: u64) {
    Mock::given(method("POST"))
        .and(path("/v1/chat/completions"))
        .and(body_partial_json(json!({"model": model})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "model": model,
            "choices": [{"message": {"content": content}}],
            "usage": {"prompt_tokens": 800, "completion_tokens": 300}
        })))
        .expect(expect)
        .mount(server)
        .await;
}

// ---- the runner ---------------------------------------------------------------------------------

#[tokio::test]
async fn all_assertions_pass() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Refund within 14 days.", 1).await;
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
        vec![icontains("refund"), rubric("Explains the 14-day window.")],
    )]));
    let runner = Runner::new(
        openai_target(&server.uri()),
        Some(llm_judge(&server.uri())),
        prices(),
    );
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    assert_eq!(report.status, RunStatus::Succeeded);
    assert_eq!(report.suite_key, "support-bot");
    assert_eq!(report.trials.len(), 1);
    assert_eq!(report.trials[0].scores.len(), 2);
    assert!(report.trials[0].is_passed);
    assert_eq!(report.outcomes.len(), 1);
    assert!(report.outcomes[0].is_passed);
    assert_eq!(report.summary.as_ref().unwrap().trials_passed, 1);
    // The judge cost is summed into the trial, not into the target's output.
    assert_eq!(report.trials[0].judge_cost_micro_usd, Some(MicroUsd(5_000)));
    // Each score carries what it cost: the rule nothing, the judge its own call.
    let trial = serde_json::to_value(&report.trials[0]).unwrap();
    assert_eq!(trial["scores"][0]["costMicroUsd"], 0);
    assert_eq!(trial["scores"][1]["costMicroUsd"], 5_000);
    assert_eq!(
        report.summary.as_ref().unwrap().cost_micro_usd,
        Some(MicroUsd(300 + 5_000))
    );
    server.verify().await;
}

#[tokio::test]
async fn a_rule_failure_skips_the_judge() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Your order shipped.", 1).await;
    // A judge call would be a second request; none may arrive.
    mock_completion(&server, JUDGE_MODEL, "{\"reason\": \"x\", \"score\": 5}", 0).await;
    let plan = plan_for(suite(vec![case(
        "refund-policy",
        "How do I get a refund?",
        vec![icontains("refund"), rubric("Explains the 14-day window.")],
    )]));
    let runner = Runner::new(
        openai_target(&server.uri()),
        Some(llm_judge(&server.uri())),
        prices(),
    );
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let trial = &report.trials[0];
    assert_eq!(trial.scores.len(), 1);
    assert_eq!(trial.scores[0].metric, "icontains");
    assert!(!trial.is_passed);
    assert_eq!(trial.judge_cost_micro_usd, Some(MicroUsd(0)));
    assert_eq!(report.status, RunStatus::Succeeded);
    assert_eq!(report.summary.as_ref().unwrap().trials_passed, 0);
    server.verify().await;
}

#[tokio::test]
async fn judges_run_when_skipping_is_turned_off() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Your order shipped.", 1).await;
    mock_completion(
        &server,
        JUDGE_MODEL,
        "{\"reason\": \"kind\", \"score\": 5}",
        1,
    )
    .await;
    let mut suite = suite(vec![case(
        "refund-policy",
        "How do I get a refund?",
        vec![icontains("refund"), rubric("Explains the 14-day window.")],
    )]);
    suite.defaults.skip_judges_on_rule_failure = false;
    let plan = plan_for(suite);
    let runner = Runner::new(
        openai_target(&server.uri()),
        Some(llm_judge(&server.uri())),
        prices(),
    );
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    assert_eq!(report.trials[0].scores.len(), 2);
    assert!(report.trials[0].scores[1].is_passed);
    assert!(!report.trials[0].is_passed);
    server.verify().await;
}

#[tokio::test]
async fn a_judge_that_cannot_answer_is_the_trials_error() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Refund within 14 days.", 1).await;
    mock_completion(&server, JUDGE_MODEL, "not json at all", 1).await;
    let plan = plan_for(suite(vec![case(
        "refund-policy",
        "How do I get a refund?",
        vec![icontains("refund"), rubric("Explains the 14-day window.")],
    )]));
    let runner = Runner::new(
        openai_target(&server.uri()),
        Some(llm_judge(&server.uri())),
        prices(),
    );
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let trial = &report.trials[0];
    let error = trial.error.as_deref().unwrap();
    assert!(error.contains("could not be read"), "{error}");
    // The rule still scored; the judge contributed no score.
    assert_eq!(trial.scores.len(), 1);
    assert_eq!(trial.scores[0].source, hyperion_core::ScoreSource::Rule);
    assert!(!trial.is_passed);
    assert_eq!(report.status, RunStatus::Failed);
    server.verify().await;
}

#[tokio::test]
async fn a_judge_assertion_without_a_judge_fails_with_its_code() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Refund within 14 days.", 1).await;
    let plan = plan_for(suite(vec![case(
        "refund-policy",
        "How do I get a refund?",
        vec![rubric("Explains the 14-day window.")],
    )]));
    let runner = Runner::new(openai_target(&server.uri()), None, prices());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let score = &report.trials[0].scores[0];
    assert_eq!(score.metric, "llm_rubric");
    assert_eq!(score.reason.as_deref(), Some("judge_not_configured"));
    assert!(!score.is_passed);
    assert!(!report.trials[0].is_passed);
}

#[tokio::test]
async fn a_target_500_is_the_trials_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/turn"))
        .respond_with(ResponseTemplate::new(500).set_body_string("boom: secret internal detail"))
        .mount(&server)
        .await;
    let plan = plan_for(suite(vec![case("refund-policy", "hello", Vec::new())]));
    let runner = Runner::new(http_target(&server.uri()), None, prices());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let trial = &report.trials[0];
    assert!(trial.output.is_none());
    assert!(trial.scores.is_empty());
    assert!(!trial.is_passed);
    let error = trial.error.as_deref().unwrap();
    assert!(error.contains("500"), "{error}");
    // The upstream body never reaches the report.
    assert!(!error.contains("secret"), "{error}");
    assert_eq!(report.status, RunStatus::Failed);
    assert_eq!(report.summary.as_ref().unwrap().errors, 1);
    assert!(!report.outcomes[0].is_passed);
}

#[tokio::test]
async fn a_slow_target_times_out() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/turn"))
        .respond_with(
            ResponseTemplate::new(200)
                .set_delay(Duration::from_secs(2))
                .set_body_json(json!({"output": "late"})),
        )
        .mount(&server)
        .await;
    let mut suite = suite(vec![case("refund-policy", "hello", Vec::new())]);
    suite.defaults.timeout_ms = 100;
    let plan = plan_for(suite);
    let runner = Runner::new(http_target(&server.uri()), None, prices());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let error = report.trials[0].error.as_deref().unwrap();
    assert!(error.to_lowercase().contains("timeout"), "{error}");
    assert_eq!(report.status, RunStatus::Failed);
}

#[tokio::test]
async fn the_budget_stops_scheduling_and_still_aggregates() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Refund within 14 days.", 1).await;
    let mut plan = plan_for(suite(vec![
        case(
            "a-refund",
            "How do I get a refund?",
            vec![icontains("refund")],
        ),
        case(
            "b-refund",
            "How do I get a refund?",
            vec![icontains("refund")],
        ),
        case(
            "c-refund",
            "How do I get a refund?",
            vec![icontains("refund")],
        ),
    ]));
    plan.budget_micro_usd = Some(350);
    plan.concurrency = Some(1);
    let runner = Runner::new(openai_target(&server.uri()), None, prices());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    // One trial ran (it cost 300 micro-USD, the estimator's per-trial figure), then reserving the
    // next one would pass the 350 micro-USD budget and stopped the queue.
    assert_eq!(report.trials.len(), 1);
    assert_eq!(report.status, RunStatus::Failed);
    assert_eq!(report.error.as_deref(), Some("budget_exceeded"));
    assert_eq!(report.outcomes.len(), 3);
    assert_eq!(report.outcomes[0].trials, 1);
    assert_eq!(report.outcomes[1].trials, 0);
    assert!(!report.outcomes[1].is_passed);
    server.verify().await;
}

#[tokio::test]
async fn the_budget_reserves_in_flight_trials_at_concurrency_eight() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Refund within 14 days.", 3).await;
    let cases = (0..8)
        .map(|index| {
            case(
                &format!("refund-{index}"),
                "How do I get a refund?",
                vec![icontains("refund")],
            )
        })
        .collect();
    let mut plan = plan_for(suite(cases));
    plan.budget_micro_usd = Some(1_000);
    plan.concurrency = Some(8);
    let runner = Runner::new(openai_target(&server.uri()), None, prices());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    // Each trial costs 300 and the estimator knows it: three fit inside 1000 while in flight, and
    // the fourth reservation does not. More than that would have started under the old check.
    assert_eq!(report.trials.len(), 3);
    assert_eq!(
        report.summary.as_ref().unwrap().cost_micro_usd,
        Some(MicroUsd(900))
    );
    assert!(
        report.summary.as_ref().unwrap().cost_micro_usd.unwrap().0 <= 1_000 + 300,
        "spent {} passed the budget plus one trial",
        report.summary.as_ref().unwrap().cost_micro_usd.unwrap().0
    );
    assert_eq!(report.status, RunStatus::Failed);
    assert_eq!(report.error.as_deref(), Some("budget_exceeded"));
    server.verify().await;
}

/// An HTTP target the plan cannot price, whose response names a priced model and its usage, so
/// each trial has a real cost the runner only learns after the first call.
fn unpriced_target(uri: &str) -> Arc<dyn Target> {
    let config = TargetConfig::Http(HttpTargetConfig {
        method: "POST".to_owned(),
        url: format!("{uri}/turn"),
        headers: BTreeMap::new(),
        body: Some(json!({"input": "{{ input }}"})),
        response: ResponseMapping {
            text: "/output".to_owned(),
            tool_calls: None,
            context: None,
            tokens_input: Some("/usage/input".to_owned()),
            tokens_output: Some("/usage/output".to_owned()),
            model: Some("/model".to_owned()),
        },
        retry_on_5xx: false,
    });
    build_target(
        &config,
        &MapSecrets::default(),
        client(),
        EgressPolicy::default(),
        prices(),
    )
    .unwrap()
}

async fn mock_turn(server: &MockServer, input: &str, tokens: u64) {
    Mock::given(method("POST"))
        .and(path("/turn"))
        .and(body_partial_json(json!({"input": input})))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "output": "Refund within 14 days.",
            "model": TARGET_MODEL,
            "usage": {"input": tokens, "output": tokens}
        })))
        .mount(server)
        .await;
}

fn refund_case(key: &str, input: &str) -> CaseSpec {
    case(key, input, vec![icontains("refund")])
}

#[tokio::test]
async fn an_unpriced_target_runs_one_trial_alone_before_trusting_an_estimate() {
    let server = MockServer::start().await;
    mock_turn(&server, "q", 10_000).await;
    let cases: Vec<CaseSpec> = (0..8).map(|n| refund_case(&format!("c{n}"), "q")).collect();
    let runner = Runner::new(unpriced_target(&server.uri()), None, prices());

    let free = runner
        .run(&plan_for(suite(cases.clone())), &NoopObserver)
        .await
        .unwrap();
    let one = free.trials.first().map(trial_cost).unwrap().unwrap().0;
    assert!(
        one > 0,
        "the target must cost something for this test to mean anything"
    );

    let mut plan = plan_for(suite(cases));
    plan.budget_micro_usd = Some(one + one / 2);
    plan.concurrency = Some(8);
    let report = runner.run(&plan, &NoopObserver).await.unwrap();
    // With an estimate of zero all eight would have started at once.
    assert_eq!(report.trials.len(), 1);
    assert_eq!(report.error.as_deref(), Some("budget_exceeded"));
}

#[tokio::test]
async fn waiting_for_a_reservation_is_not_a_budget_stop() {
    let server = MockServer::start().await;
    mock_turn(&server, "dear", 20_000).await;
    mock_turn(&server, "cheap", 100).await;
    let cases = vec![
        refund_case("a-dear", "dear"),
        refund_case("b-cheap", "cheap"),
        refund_case("c-cheap", "cheap"),
    ];
    let runner = Runner::new(unpriced_target(&server.uri()), None, prices());
    let free = runner
        .run(&plan_for(suite(cases.clone())), &NoopObserver)
        .await
        .unwrap();
    let cost_of = |key: &str| {
        free.trials
            .iter()
            .find(|trial| trial.case_key == key)
            .map(trial_cost)
            .unwrap()
            .unwrap()
            .0
    };
    let (dear, cheap) = (cost_of("a-dear"), cost_of("b-cheap"));
    assert!(dear > 2 * cheap);

    // After the dear trial the estimate is `dear`: the third trial must wait for the second's
    // reservation to be released, and then it fits.
    let mut plan = plan_for(suite(cases));
    plan.budget_micro_usd = Some(2 * dear + 2 * cheap);
    plan.concurrency = Some(2);
    let report = runner.run(&plan, &NoopObserver).await.unwrap();
    assert_eq!(report.trials.len(), 3);
    assert_eq!(report.error, None);
    assert_eq!(report.status, RunStatus::Succeeded);
}

struct CancelAfter {
    done: AtomicU32,
    limit: u32,
}

#[async_trait::async_trait]
impl RunObserver for CancelAfter {
    async fn trial_finished(
        &self,
        _trial: &hyperion_core::TrialResult,
        done: u32,
        _total: u32,
    ) -> Result<(), crate::EvalError> {
        self.done.store(done, Ordering::SeqCst);
        Ok(())
    }

    fn is_cancelled(&self) -> bool {
        self.done.load(Ordering::SeqCst) >= self.limit
    }
}

#[tokio::test]
async fn cancellation_stops_new_trials() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Refund within 14 days.", 1).await;
    let mut plan = plan_for(suite(vec![
        case(
            "a-refund",
            "How do I get a refund?",
            vec![icontains("refund")],
        ),
        case(
            "b-refund",
            "How do I get a refund?",
            vec![icontains("refund")],
        ),
    ]));
    plan.concurrency = Some(1);
    let observer = CancelAfter {
        done: AtomicU32::new(0),
        limit: 1,
    };
    let runner = Runner::new(openai_target(&server.uri()), None, prices());
    let report = runner.run(&plan, &observer).await.unwrap();

    assert_eq!(report.status, RunStatus::Cancelled);
    assert_eq!(report.trials.len(), 1);
    assert_eq!(report.outcomes.len(), 2);
    assert!(report.error.is_none());
    server.verify().await;
}

#[tokio::test]
async fn an_observer_error_stops_the_run() {
    struct FailingObserver;

    #[async_trait::async_trait]
    impl RunObserver for FailingObserver {
        async fn trial_finished(
            &self,
            _trial: &hyperion_core::TrialResult,
            _done: u32,
            _total: u32,
        ) -> Result<(), crate::EvalError> {
            Err(crate::EvalError::Observer("the sink closed".to_owned()))
        }
    }

    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Refund within 14 days.", 1).await;
    let mut plan = plan_for(suite(vec![
        case(
            "a-refund",
            "How do I get a refund?",
            vec![icontains("refund")],
        ),
        case(
            "b-refund",
            "How do I get a refund?",
            vec![icontains("refund")],
        ),
    ]));
    plan.concurrency = Some(1);
    let runner = Runner::new(openai_target(&server.uri()), None, prices());
    let error = runner.run(&plan, &FailingObserver).await.unwrap_err();

    assert!(matches!(error, crate::EvalError::Observer(_)), "{error}");
    // The second trial never started after the observer refused the first.
    server.verify().await;
}

/// Answers in the case's own text, slowly for the cases whose input starts with `a-`.
struct UnorderedTarget;

#[async_trait::async_trait]
impl Target for UnorderedTarget {
    async fn call(&self, req: &TargetRequest) -> Result<TargetOutput, ProviderError> {
        let content = req
            .messages
            .first()
            .map_or_else(String::new, |message| message.content.clone());
        let delay = if content.starts_with("a-") { 80 } else { 5 };
        tokio::time::sleep(Duration::from_millis(delay)).await;
        Ok(TargetOutput {
            text: content,
            latency_ms: delay,
            ..TargetOutput::default()
        })
    }

    fn cache_identity(&self) -> Value {
        json!({"kind": "unordered-test-target"})
    }
}

#[tokio::test]
async fn results_are_ordered_by_case_then_index() {
    let plan = plan_for(suite(vec![
        case("a-one", "a-one", Vec::new()),
        case("a-two", "a-two", Vec::new()),
        case("b-one", "b-one", Vec::new()),
        case("b-two", "b-two", Vec::new()),
    ]));
    let mut plan = plan;
    plan.concurrency = Some(8);
    plan.trials = Some(2);
    let runner = Runner::new(Arc::new(UnorderedTarget), None, prices());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let order: Vec<(&str, u32)> = report
        .trials
        .iter()
        .map(|trial| (trial.case_key.as_str(), trial.index))
        .collect();
    assert_eq!(
        order,
        vec![
            ("a-one", 0),
            ("a-one", 1),
            ("a-two", 0),
            ("a-two", 1),
            ("b-one", 0),
            ("b-one", 1),
            ("b-two", 0),
            ("b-two", 1),
        ]
    );
}

#[tokio::test]
async fn a_required_case_missing_from_the_run_fails_the_gate() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Refund within 14 days.", 1).await;
    let mut plan = plan_for(suite(vec![case(
        "refund-policy",
        "How do I get a refund?",
        vec![icontains("refund")],
    )]));
    plan.required_case_keys.insert("refund-policy".to_owned());
    plan.required_case_keys.insert("deleted-case".to_owned());
    let runner = Runner::new(openai_target(&server.uri()), None, prices());
    let mut report = runner.run(&plan, &NoopObserver).await.unwrap();
    finish(&mut report, &plan, None, Some(&GateSpec::default()));

    let gate = report.gate.unwrap();
    assert!(!gate.is_passed);
    assert!(
        gate.reasons
            .iter()
            .any(|reason| reason.code == GateReasonCode::RequiredCaseFailed
                && reason.message.contains("deleted-case"))
    );
}

#[tokio::test]
async fn a_baseline_produces_a_comparison() {
    let server = MockServer::start().await;
    mock_completion(&server, TARGET_MODEL, "Refund within 14 days.", 2).await;
    let plan = plan_for(suite(vec![case(
        "refund-policy",
        "How do I get a refund?",
        vec![icontains("refund")],
    )]));
    let runner = Runner::new(openai_target(&server.uri()), None, prices());
    let mut base = runner.run(&plan, &NoopObserver).await.unwrap();
    finish(&mut base, &plan, None, None);
    let mut head = runner.run(&plan, &NoopObserver).await.unwrap();
    finish(&mut head, &plan, Some(&base), None);

    let comparison = head.comparison.unwrap();
    assert_eq!(comparison.unchanged, 1);
    assert_eq!(comparison.regressed, 0);
    assert!(comparison.pass_rate_delta.abs() < f64::EPSILON);
}

// ---- the estimate -------------------------------------------------------------------------------

#[test]
fn estimate_counts_cases_trials_and_judge_calls() {
    let mut plan = plan_for(suite(vec![
        case("a", "one", vec![icontains("x")]),
        case("b", "two", vec![icontains("x"), rubric("good")]),
    ]));
    plan.trials = Some(3);
    let priced = estimate(&plan, &prices(), Some(TARGET_MODEL));

    assert_eq!(priced.cases, 2);
    assert_eq!(priced.trials, 6);
    // 3 trials * 300 (one target call) + 3 trials * 600 (target plus one judge).
    assert_eq!(priced.estimated_cost_micro_usd, MicroUsd(2_700));
}

#[test]
fn estimate_needs_a_model_to_price() {
    let plan = plan_for(suite(vec![case("a", "one", Vec::new())]));
    let unpriced = estimate(&plan, &prices(), None);
    assert_eq!(unpriced.trials, 1);
    assert_eq!(unpriced.estimated_cost_micro_usd, MicroUsd(0));
    let unknown = estimate(&plan, &prices(), Some("no-such-model"));
    assert_eq!(unknown.estimated_cost_micro_usd, MicroUsd(0));
}

#[test]
fn estimate_allows_a_case_level_trial_override() {
    let mut overridden = case("b", "two", Vec::new());
    overridden.trials = Some(5);
    let plan = plan_for(suite(vec![case("a", "one", Vec::new()), overridden]));
    let priced = estimate(&plan, &prices(), Some(TARGET_MODEL));
    assert_eq!(priced.trials, 6);
}

#[test]
fn empty_suite_estimates_to_zero() {
    let priced = estimate(&plan_for(suite(Vec::new())), &prices(), Some(TARGET_MODEL));
    assert_eq!((priced.cases, priced.trials), (0, 0));
    assert_eq!(priced.estimated_cost_micro_usd, MicroUsd(0));
}

// ---- code scorers -------------------------------------------------------------------------------

fn http_scorer_assertion(uri: &str) -> Assertion {
    assertion(AssertionKind::Http {
        url: format!("{uri}/score"),
        headers: BTreeMap::new(),
        timeout_ms: None,
    })
}

fn http_scorer(assertions: &[Assertion]) -> Arc<dyn CodeScorer> {
    Arc::new(
        HttpCodeScorer::new(
            client(),
            EgressPolicy::default(),
            &MapSecrets::default(),
            assertions,
        )
        .unwrap(),
    )
}

#[tokio::test]
async fn an_http_scorer_gives_a_code_score() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/turn"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"output": "a helpful answer"})),
        )
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/score"))
        .respond_with(
            ResponseTemplate::new(200).set_body_json(json!({"score": 0.9, "reason": "clear"})),
        )
        .expect(1)
        .mount(&server)
        .await;
    let assertion = http_scorer_assertion(&server.uri());
    let plan = plan_for(suite(vec![case(
        "answer-quality",
        "help",
        vec![assertion.clone()],
    )]));
    let runner = Runner::new(http_target(&server.uri()), None, prices())
        .with_code_scorers(vec![http_scorer(&[assertion])]);
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    assert_eq!(report.status, RunStatus::Succeeded);
    let trial = &report.trials[0];
    assert!(trial.error.is_none());
    assert_eq!(trial.scores.len(), 1);
    let score = &trial.scores[0];
    assert_eq!(score.metric, "http");
    assert_eq!(score.source, hyperion_core::ScoreSource::Code);
    assert!((score.value - 0.9).abs() < 1e-9);
    assert!(score.is_passed, "0.9 clears the 0.5 default threshold");
    assert_eq!(score.reason.as_deref(), Some("clear"));
    assert_eq!(score.cost_micro_usd, Some(MicroUsd(0)));
    assert!(trial.is_passed);
    server.verify().await;
}

#[tokio::test]
async fn a_failing_http_scorer_fails_the_assertion_not_the_trial() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/turn"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"output": "answer"})))
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/score"))
        .respond_with(ResponseTemplate::new(500).set_body_string("secret internal detail"))
        .mount(&server)
        .await;
    let assertion = http_scorer_assertion(&server.uri());
    let plan = plan_for(suite(vec![case(
        "answer-quality",
        "help",
        vec![assertion.clone()],
    )]));
    let runner = Runner::new(http_target(&server.uri()), None, prices())
        .with_code_scorers(vec![http_scorer(&[assertion])]);
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let trial = &report.trials[0];
    assert!(
        trial.error.is_none(),
        "a scorer failure is a score, not a trial error"
    );
    assert!(!trial.is_passed);
    let score = &trial.scores[0];
    assert_eq!(score.value, 0.0);
    assert!(!score.is_passed);
    let reason = score.reason.as_deref().unwrap();
    assert!(reason.contains("500"), "{reason}");
    assert!(!reason.contains("secret internal"), "{reason}");
    assert!(trial.output.is_some(), "the target output survives");
}

#[tokio::test]
async fn a_script_assertion_without_a_scorer_is_a_trial_error() {
    // The worker (server) passes no script scorer, so a script assertion smuggled past the API
    // refuses the trial.
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/turn"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({"output": "answer"})))
        .mount(&server)
        .await;
    let script = assertion(AssertionKind::Script {
        command: vec!["python3".to_owned()],
        timeout_ms: None,
    });
    let plan = plan_for(suite(vec![case("answer-quality", "help", vec![script])]));
    let runner = Runner::new(http_target(&server.uri()), None, prices());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let trial = &report.trials[0];
    assert!(trial.scores.is_empty());
    let error = trial.error.as_deref().unwrap();
    assert!(error.contains("Script scorers run only"), "{error}");
    assert_eq!(report.status, RunStatus::Failed);
}

#[test]
fn a_simulated_trial_estimates_max_turns_of_calls() {
    let suite = SuiteSpec {
        version: 1,
        key: "sim".to_owned(),
        name: "Sim".to_owned(),
        description: None,
        extends: Vec::new(),
        target: Some(serde_json::json!({"kind": "openai", "model": TARGET_MODEL})),
        judge: None,
        defaults: SuiteDefaults::default(),
        triggers: Vec::new(),
        opt_outs: Default::default(),
        cases: vec![CaseSpec {
            key: "chat".to_owned(),
            description: None,
            input: None,
            simulate: Some(hyperion_core::SimulateSpec {
                persona: "A customer".to_owned(),
                goal: "Get a refund".to_owned(),
                max_turns: 4,
                opening_message: Some("Hi".to_owned()),
                language: None,
            }),
            attack: None,
            vars: BTreeMap::new(),
            expected: None,
            context: Vec::new(),
            assert: Vec::new(),
            tags: Vec::new(),
            policy: CasePolicy::Default,
            trials: None,
            source_trace_id: None,
        }],
    };
    let estimated = estimate(&plan_for(suite), &prices(), Some(TARGET_MODEL));
    // 4 target calls + 5 simulator calls at the judge rate.
    let one_call = (800 * 150 + 300 * 600) / 1_000;
    assert_eq!(estimated.estimated_cost_micro_usd, MicroUsd(one_call * 9));
    assert_eq!((estimated.cases, estimated.trials), (1, 1));
}

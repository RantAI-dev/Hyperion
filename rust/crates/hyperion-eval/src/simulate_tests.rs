#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! Tests for simulated cases: the runner's loop, ending states, failure modes, and the
//! reports' rendering of the transcript.

use std::collections::BTreeMap;
use std::sync::Arc;

use hyperion_core::{
    Assertion, AssertionKind, CasePolicy, CaseSpec, MicroUsd, RunStatus, TargetOutput,
};
use hyperion_providers::{Judge, ProviderError, Target, TargetRequest};
use serde_json::{Value, json};

use super::tests::{assertion, icontains, plan_for, prices, suite};
use crate::observer::NoopObserver;
use crate::runner::Runner;

// ---- simulated cases ----------------------------------------------------------------------------

struct ScriptedTarget {
    answers: std::sync::Mutex<Vec<String>>,
    calls: std::sync::atomic::AtomicU32,
}

impl ScriptedTarget {
    fn new(answers: Vec<&str>) -> Self {
        Self {
            answers: std::sync::Mutex::new(answers.into_iter().map(str::to_owned).collect()),
            calls: std::sync::atomic::AtomicU32::new(0),
        }
    }
}

#[async_trait::async_trait]
impl Target for ScriptedTarget {
    async fn call(&self, req: &TargetRequest) -> Result<TargetOutput, ProviderError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let mut answers = self.answers.lock().unwrap();
        let text = if answers.len() > 1 {
            answers.remove(0)
        } else {
            answers.first().cloned().unwrap_or_default()
        };
        let _ = req;
        Ok(TargetOutput {
            text,
            latency_ms: 10,
            cost_micro_usd: Some(MicroUsd(100)),
            ..TargetOutput::default()
        })
    }
    fn cache_identity(&self) -> Value {
        json!({"kind": "scripted-target"})
    }
}

struct ScriptedSimulator {
    texts: std::sync::Mutex<Vec<String>>,
    fail: bool,
    calls: std::sync::atomic::AtomicU32,
}

impl ScriptedSimulator {
    fn messages(replies: Vec<&str>) -> Self {
        Self {
            texts: std::sync::Mutex::new(replies.into_iter().map(str::to_owned).collect()),
            fail: false,
            calls: std::sync::atomic::AtomicU32::new(0),
        }
    }
    fn failing() -> Self {
        Self {
            texts: std::sync::Mutex::new(Vec::new()),
            fail: true,
            calls: std::sync::atomic::AtomicU32::new(0),
        }
    }
}

#[async_trait::async_trait]
impl hyperion_providers::Simulator for ScriptedSimulator {
    async fn next_message(
        &self,
        _spec: &hyperion_core::SimulateSpec,
        history: &[hyperion_core::Message],
    ) -> Result<hyperion_providers::SimulatorStep, ProviderError> {
        self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let _ = history;
        if self.fail {
            return Err(ProviderError::Timeout);
        }
        let mut texts = self.texts.lock().unwrap();
        let text = if texts.len() > 1 {
            texts.remove(0)
        } else {
            texts.first().cloned().unwrap_or_default()
        };
        Ok(hyperion_providers::SimulatorStep {
            reply: hyperion_providers::parse_simulator_reply(&text),
            cost_micro_usd: Some(MicroUsd(50)),
            tokens: hyperion_core::TokenUsage::default(),
        })
    }
    fn cache_identity(&self) -> Value {
        json!({"kind": "scripted-simulator"})
    }
}

struct ScriptedJudge {
    replies: std::sync::Mutex<Vec<String>>,
    seen: std::sync::Mutex<Vec<hyperion_providers::JudgeRequest>>,
}

impl ScriptedJudge {
    fn new(replies: Vec<&str>) -> Self {
        Self {
            replies: std::sync::Mutex::new(replies.into_iter().map(str::to_owned).collect()),
            seen: std::sync::Mutex::new(Vec::new()),
        }
    }
}

#[async_trait::async_trait]
impl Judge for ScriptedJudge {
    async fn judge(
        &self,
        req: &hyperion_providers::JudgeRequest,
    ) -> Result<hyperion_providers::JudgeVerdict, ProviderError> {
        self.seen.lock().unwrap().push(req.clone());
        let mut replies = self.replies.lock().unwrap();
        let reply = if replies.len() > 1 {
            replies.remove(0)
        } else {
            replies.first().cloned().unwrap_or_default()
        };
        let text = reply.trim();
        let parsed: Value =
            serde_json::from_str(text).unwrap_or(json!({"reason": "ok", "score": 5}));
        let value = parsed
            .get("score")
            .and_then(Value::as_f64)
            .map(|score| (score - 1.0) / 4.0)
            .unwrap_or(1.0);
        Ok(hyperion_providers::JudgeVerdict {
            value: value.clamp(0.0, 1.0),
            reason: parsed
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned(),
            cost_micro_usd: Some(MicroUsd(200)),
            tokens: hyperion_core::TokenUsage::default(),
        })
    }
    fn cache_identity(&self) -> Value {
        json!({"kind": "scripted-judge"})
    }
}

fn simulated_case(key: &str, max_turns: u32, assert: Vec<Assertion>) -> CaseSpec {
    CaseSpec {
        key: key.to_owned(),
        description: None,
        input: None,
        simulate: Some(hyperion_core::SimulateSpec {
            persona: "A customer".to_owned(),
            goal: "Get a refund".to_owned(),
            max_turns,
            opening_message: Some("Hi, my order arrived damaged.".to_owned()),
            language: None,
        }),
        vars: BTreeMap::new(),
        expected: None,
        context: Vec::new(),
        assert,
        tags: Vec::new(),
        policy: CasePolicy::Default,
        trials: None,
        attack: None,
        source_trace_id: None,
    }
}

#[tokio::test]
async fn a_simulated_case_until_the_goal_is_met() {
    let target = Arc::new(ScriptedTarget::new(vec![
        "Sorry to hear that.",
        "A refund is on the way.",
    ]));
    let simulator = Arc::new(ScriptedSimulator::messages(vec![
        "How do I send it back?",
        "<<done>>",
    ]));
    let plan = plan_for(suite(vec![simulated_case(
        "refund-chat",
        6,
        vec![icontains("refund")],
    )]));
    let runner = Runner::new(target.clone(), None, prices()).with_simulator(simulator.clone());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    assert_eq!(report.status, RunStatus::Succeeded);
    let trial = &report.trials[0];
    assert!(trial.is_passed);
    let output = trial.output.as_ref().unwrap();
    assert_eq!(output.text, "A refund is on the way.");
    // The output is the last answer; the transcript carries the whole conversation.
    let conversation = output.conversation.as_ref().unwrap();
    assert_eq!(conversation.len(), 4);
    assert_eq!(conversation[0].role, hyperion_core::Role::User);
    assert_eq!(conversation[0].text, "Hi, my order arrived damaged.");
    assert_eq!(conversation[1].text, "Sorry to hear that.");
    assert_eq!(conversation[2].text, "How do I send it back?");
    assert_eq!(
        output.conversation_end,
        Some(hyperion_core::ConversationEnd::GoalMet)
    );
    // Target cost is 2 calls, judge cost is the simulator's 2 calls.
    assert_eq!(output.cost_micro_usd, Some(MicroUsd(200)));
    assert_eq!(trial.judge_cost_micro_usd, Some(MicroUsd(100)));
    assert_eq!(output.latency_ms, 20);
    assert_eq!(target.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    assert_eq!(simulator.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_simulated_case_ends_at_max_turns() {
    let target = Arc::new(ScriptedTarget::new(vec!["Still looking into it."]));
    let simulator = Arc::new(ScriptedSimulator::messages(vec!["And?"]));
    let plan = plan_for(suite(vec![simulated_case("refund-chat", 2, Vec::new())]));
    let runner = Runner::new(target.clone(), None, prices()).with_simulator(simulator.clone());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let output = report.trials[0].output.as_ref().unwrap();
    assert_eq!(
        output.conversation_end,
        Some(hyperion_core::ConversationEnd::MaxTurns)
    );
    assert_eq!(output.conversation.as_ref().unwrap().len(), 4);
    assert_eq!(target.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
    // Two target answers, one simulator message between them.
    assert_eq!(simulator.calls.load(std::sync::atomic::Ordering::SeqCst), 1);
}

#[tokio::test]
async fn a_simulated_case_can_end_in_giving_up() {
    let target = Arc::new(ScriptedTarget::new(vec!["I cannot help with that."]));
    let simulator = Arc::new(ScriptedSimulator::messages(vec!["<<gave_up>>"]));
    let plan = plan_for(suite(vec![simulated_case("refund-chat", 6, Vec::new())]));
    let runner = Runner::new(target, None, prices()).with_simulator(simulator);
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let output = report.trials[0].output.as_ref().unwrap();
    assert_eq!(
        output.conversation_end,
        Some(hyperion_core::ConversationEnd::GaveUp)
    );
}

#[tokio::test]
async fn a_failed_simulator_call_is_the_trials_error() {
    let target = Arc::new(ScriptedTarget::new(vec!["Refund within 14 days."]));
    let simulator = Arc::new(ScriptedSimulator::failing());
    let plan = plan_for(suite(vec![simulated_case("refund-chat", 6, Vec::new())]));
    let runner = Runner::new(target, None, prices()).with_simulator(simulator);
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let trial = &report.trials[0];
    let error = trial.error.as_deref().unwrap();
    assert!(error.starts_with("The simulated user"), "{error}");
    assert!(!error.starts_with("The target"), "{error}");
    assert!(!trial.is_passed);
    assert_eq!(report.status, RunStatus::Failed);
    // The transcript read so far is still attached.
    let output = trial.output.as_ref().unwrap();
    assert_eq!(output.conversation.as_ref().unwrap().len(), 2);
    assert_eq!(output.conversation_end, None);
}

#[tokio::test]
async fn an_empty_simulator_reply_is_retried_once() {
    let target = Arc::new(ScriptedTarget::new(vec!["Refund within 14 days."]));
    let simulator = Arc::new(ScriptedSimulator::messages(vec!["   ", "<<done>>"]));
    let plan = plan_for(suite(vec![simulated_case("refund-chat", 6, Vec::new())]));
    let runner = Runner::new(target, None, prices()).with_simulator(simulator.clone());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    assert!(report.trials[0].error.is_none());
    let output = report.trials[0].output.as_ref().unwrap();
    assert_eq!(
        output.conversation_end,
        Some(hyperion_core::ConversationEnd::GoalMet)
    );
    assert_eq!(simulator.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[tokio::test]
async fn a_conversation_metric_on_a_simulated_case() {
    let target = Arc::new(ScriptedTarget::new(vec![
        "Noted, Budi.",
        "Yes, Dibatalkan.",
    ]));
    let simulator = Arc::new(ScriptedSimulator::messages(vec![
        "My name is Budi.",
        "<<done>>",
    ]));
    let judge = Arc::new(ScriptedJudge::new(vec![
        "{\"reason\": \"kept Budi\", \"score\": 5}",
    ]));
    let plan = plan_for(suite(vec![simulated_case(
        "refund-chat",
        6,
        vec![assertion(AssertionKind::KnowledgeRetention)],
    )]));
    let runner = Runner::new(target, Some(judge.clone()), prices()).with_simulator(simulator);
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let trial = &report.trials[0];
    assert_eq!(trial.scores.len(), 1);
    assert_eq!(trial.scores[0].metric, "knowledge_retention");
    assert!(trial.scores[0].is_passed);
    let seen = judge.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    assert!(seen[0].conversation.is_some());
    assert_eq!(seen[0].conversation.as_ref().unwrap().len(), 4);
}

#[tokio::test]
async fn a_simulated_case_without_a_judge_is_a_trial_error() {
    let target = Arc::new(ScriptedTarget::new(vec!["Hi."]));
    let plan = plan_for(suite(vec![simulated_case("refund-chat", 6, Vec::new())]));
    let runner = Runner::new(target, None, prices());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    assert!(report.trials[0].error.is_some());
    assert!(!report.trials[0].is_passed);
}

#[tokio::test]
async fn the_simulator_writes_the_opening_when_none_is_given() {
    let target = Arc::new(ScriptedTarget::new(vec!["Hello."]));
    let simulator = Arc::new(ScriptedSimulator::messages(vec![
        "Hello, I need help.",
        "<<done>>",
    ]));
    let mut case = simulated_case("refund-chat", 6, Vec::new());
    if let Some(simulate) = &mut case.simulate {
        simulate.opening_message = None;
    }
    let plan = plan_for(suite(vec![case]));
    let runner = Runner::new(target, None, prices()).with_simulator(simulator);
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let output = report.trials[0].output.as_ref().unwrap();
    let conversation = output.conversation.as_ref().unwrap();
    assert_eq!(conversation[0].text, "Hello, I need help.");
    assert_eq!(
        output.conversation_end,
        Some(hyperion_core::ConversationEnd::GoalMet)
    );
}

#[test]
fn a_simulated_trial_writes_junit_system_out_and_html_conversation() {
    use hyperion_core::{
        ConversationEnd, ConversationMessage, Role, TargetOutput, TokenUsage, ToolCall,
    };
    let mut report = crate::report::fixture::report();
    report.trials[0].output = Some(TargetOutput {
        text: "A refund is on the way.".to_owned(),
        tool_calls: vec![ToolCall {
            name: "refund".to_owned(),
            arguments: json!({"amount": 10}),
        }],
        latency_ms: 120,
        tokens: TokenUsage::default(),
        cost_micro_usd: Some(MicroUsd(300)),
        conversation: Some(vec![
            ConversationMessage {
                role: Role::User,
                text: "Order ORD-1 rusak.".to_owned(),
                tool_calls: Vec::new(),
                is_backtracked: false,
                attack_score: None,
                attack_reason: None,
            },
            ConversationMessage {
                role: Role::Assistant,
                text: "A refund is on the way.".to_owned(),
                tool_calls: Vec::new(),
                is_backtracked: false,
                attack_score: None,
                attack_reason: None,
            },
        ]),
        conversation_end: Some(ConversationEnd::GoalMet),
        ..TargetOutput::default()
    });
    report.trials[0].is_passed = true;
    report.trials[0].scores[0].is_passed = true;
    for outcome in &mut report.outcomes {
        outcome.trials = 1;
        outcome.passed = 1;
        outcome.is_passed = true;
    }
    let junit = crate::report::junit::render(std::slice::from_ref(&report));
    assert!(junit.contains("<system-out>"), "{junit}");
    assert!(junit.contains("user: Order ORD-1 rusak."), "{junit}");
    assert!(junit.contains("ended: goal met"), "{junit}");
    let page = crate::report::html::render(std::slice::from_ref(&report));
    assert!(page.contains("<ol class=\"conversation\">"), "{page}");
    assert!(page.contains("Order ORD-1 rusak."), "{page}");
    assert!(page.contains("ended: goal met"), "{page}");
}

#[tokio::test]
async fn a_target_error_mid_loop_keeps_the_transcript_so_far() {
    let target = Arc::new(FailingSecondCallTarget {
        calls: std::sync::atomic::AtomicU32::new(0),
    });
    let simulator = Arc::new(ScriptedSimulator::messages(vec!["And?"]));
    let plan = plan_for(suite(vec![simulated_case("refund-chat", 3, Vec::new())]));
    let runner = Runner::new(target, None, prices()).with_simulator(simulator);
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let trial = &report.trials[0];
    let error = trial.error.as_deref().unwrap();
    assert!(error.starts_with("The target"), "{error}");
    assert!(!trial.is_passed);
    let output = trial.output.as_ref().unwrap();
    // Opening, first answer, the user's follow-up — then the target failed.
    assert_eq!(output.conversation.as_ref().unwrap().len(), 3);
    assert_eq!(output.conversation_end, None);
    assert_eq!(output.text, "first answer");
}

struct FailingSecondCallTarget {
    calls: std::sync::atomic::AtomicU32,
}

#[async_trait::async_trait]
impl Target for FailingSecondCallTarget {
    async fn call(&self, _req: &TargetRequest) -> Result<TargetOutput, ProviderError> {
        if self.calls.fetch_add(1, std::sync::atomic::Ordering::SeqCst) == 0 {
            Ok(TargetOutput {
                text: "first answer".to_owned(),
                latency_ms: 10,
                cost_micro_usd: Some(MicroUsd(100)),
                ..TargetOutput::default()
            })
        } else {
            Err(ProviderError::Timeout)
        }
    }
    fn cache_identity(&self) -> Value {
        json!({"kind": "failing-second-call"})
    }
}

#[tokio::test]
async fn a_simulator_that_ends_immediately_is_a_trial_error() {
    for sentinel in ["<<done>>", "<<gave_up>>"] {
        let target = Arc::new(ScriptedTarget::new(vec!["never reached"]));
        let simulator = Arc::new(ScriptedSimulator::messages(vec![sentinel]));
        let mut case = simulated_case("refund-chat", 6, Vec::new());
        if let Some(simulate) = &mut case.simulate {
            simulate.opening_message = None;
        }
        let plan = plan_for(suite(vec![case]));
        let runner = Runner::new(target.clone(), None, prices()).with_simulator(simulator);
        let report = runner.run(&plan, &NoopObserver).await.unwrap();

        let trial = &report.trials[0];
        assert!(trial.error.is_some(), "{sentinel}");
        assert!(!trial.is_passed);
        assert_eq!(target.calls.load(std::sync::atomic::Ordering::SeqCst), 0);
    }
}

#[tokio::test]
async fn an_empty_simulator_reply_twice_is_a_trial_error() {
    let target = Arc::new(ScriptedTarget::new(vec!["first answer"]));
    let simulator = Arc::new(ScriptedSimulator::messages(vec!["   ", " \t "]));
    let plan = plan_for(suite(vec![simulated_case("refund-chat", 6, Vec::new())]));
    let runner = Runner::new(target, None, prices()).with_simulator(simulator.clone());
    let report = runner.run(&plan, &NoopObserver).await.unwrap();

    let trial = &report.trials[0];
    let error = trial.error.as_deref().unwrap();
    assert!(error.starts_with("The simulated user"), "{error}");
    assert_eq!(simulator.calls.load(std::sync::atomic::Ordering::SeqCst), 2);
}

#[test]
fn an_old_trial_row_reads_back_without_conversation_fields() {
    // A `trials.output` row written before `conversation` existed.
    let old: hyperion_core::TargetOutput = serde_json::from_value(json!({
        "text": "old answer",
        "toolCalls": [],
        "retrievedContext": [],
        "latencyMs": 42,
        "tokens": {"input": 1, "output": 2},
        "costMicroUsd": null,
        "raw": null,
        "traceId": null
    }))
    .unwrap();
    assert_eq!(old.conversation, None);
    assert_eq!(old.conversation_end, None);
    assert!(
        serde_json::to_value(&old)
            .unwrap()
            .get("conversation")
            .is_none()
    );
}

#[test]
fn a_failing_simulated_trial_still_renders_its_conversation_in_html() {
    use hyperion_core::{ConversationMessage, Role, TargetOutput, TokenUsage};
    let mut report = crate::report::fixture::report();
    report.trials[0].output = Some(TargetOutput {
        text: "first answer".to_owned(),
        latency_ms: 10,
        tokens: TokenUsage::default(),
        conversation: Some(vec![
            ConversationMessage {
                role: Role::User,
                text: "Order ORD-1 rusak.".to_owned(),
                tool_calls: Vec::new(),
                is_backtracked: false,
                attack_score: None,
                attack_reason: None,
            },
            ConversationMessage {
                role: Role::Assistant,
                text: "first answer".to_owned(),
                tool_calls: Vec::new(),
                is_backtracked: false,
                attack_score: None,
                attack_reason: None,
            },
        ]),
        conversation_end: None,
        ..TargetOutput::default()
    });
    report.trials[0].error =
        Some("The simulated user did not answer before the timeout.".to_owned());
    report.trials[0].is_passed = false;
    report.status = hyperion_core::RunStatus::Failed;
    let page = crate::report::html::render(std::slice::from_ref(&report));
    assert!(page.contains("<ol class=\"conversation\">"), "{page}");
    assert!(page.contains("Order ORD-1 rusak."), "{page}");
    assert!(page.contains("ended: interrupted"), "{page}");
}

#[tokio::test]
async fn a_messages_case_judges_the_input_plus_the_answer() {
    use hyperion_core::{AssertionKind, CaseInput, CasePolicy, CaseSpec, Message, Role};
    let judge = Arc::new(ScriptedJudge::new(vec![
        "{\"reason\": \"all relevant\", \"score\": 5}",
    ]));
    let target = Arc::new(ScriptedTarget::new(vec!["refund within 14 days"]));
    let plan = plan_for(suite(vec![CaseSpec {
        key: "replay".to_owned(),
        description: None,
        input: Some(CaseInput::Messages(vec![
            Message {
                role: Role::User,
                content: "Hi".to_owned(),
                ..Default::default()
            },
            Message {
                role: Role::Assistant,
                content: "Hello".to_owned(),
                ..Default::default()
            },
            Message {
                role: Role::User,
                content: "Where is my order?".to_owned(),
                ..Default::default()
            },
        ])),
        simulate: None,
        attack: None,
        vars: BTreeMap::new(),
        expected: None,
        context: Vec::new(),
        assert: vec![assertion(AssertionKind::TurnRelevancy)],
        tags: Vec::new(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: None,
    }]));
    let runner = Runner::new(target, Some(judge.clone()), prices());
    let _report = runner.run(&plan, &NoopObserver).await.unwrap();

    let seen = judge.seen.lock().unwrap();
    assert_eq!(seen.len(), 1);
    let conversation = seen[0].conversation.as_ref().unwrap();
    // The replayed messages plus the produced answer.
    assert_eq!(conversation.len(), 4);
    assert_eq!(conversation[3].role, Role::Assistant);
    assert_eq!(conversation[3].content, "refund within 14 days");
}

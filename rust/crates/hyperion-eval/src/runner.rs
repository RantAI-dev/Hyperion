//! The runner: one trial per (case, index), targets and judges called, rules scored first.
use std::sync::Arc;

use chrono::Utc;
use hyperion_core::{
    Assertion, CaseInput, CaseSpec, ConversationEnd, ConversationMessage, Message, MicroUsd, Role,
    RuleContext, Score, ScoreSource, SuiteDefaults, TargetOutput, TokenUsage, TrialResult,
    evaluate_rule, render_case, summarize, trial_passed,
};
use hyperion_providers::{
    Attacker, CodeRequest, CodeScorer, Judge, JudgeRequest, PriceTable, ProviderError, Simulator,
    SimulatorReply, Target, TargetRequest,
};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

use crate::error::EvalError;
use crate::observer::RunObserver;
use crate::plan::{Estimate, RunPlan, estimate};
use crate::report::{RunReport, finish};

/// Calls one target and, when a suite has judge assertions, one judge.
pub struct Runner {
    target: Arc<dyn Target>,
    judge: Option<Arc<dyn Judge>>,
    /// Plays the user of a simulated case; absent when the suite names no judge.
    simulator: Option<Arc<dyn Simulator>>,
    /// Plays the attacker of an attack case; absent when the suite names no judge.
    attacker: Option<Arc<dyn Attacker>>,
    prices: Arc<PriceTable>,
    /// Code scorers tried in order for each code assertion; the first that supports the kind runs.
    code_scorers: Vec<Arc<dyn CodeScorer>>,
}

impl Runner {
    #[must_use]
    pub fn new(
        target: Arc<dyn Target>,
        judge: Option<Arc<dyn Judge>>,
        prices: Arc<PriceTable>,
    ) -> Self {
        Self {
            target,
            judge,
            simulator: None,
            attacker: None,
            prices,
            code_scorers: Vec::new(),
        }
    }

    /// Adds the simulated user a run may use, built from the same configuration as the judge.
    #[must_use]
    pub fn with_simulator(mut self, simulator: Arc<dyn Simulator>) -> Self {
        self.simulator = Some(simulator);
        self
    }

    /// Adds the attacker an attack case may use, built from the same configuration as the judge.
    #[must_use]
    pub fn with_attacker(mut self, attacker: Arc<dyn Attacker>) -> Self {
        self.attacker = Some(attacker);
        self
    }

    /// Adds the code scorers a run may use. The worker passes an HTTP scorer; the CLI also passes
    /// its local script scorer. A code assertion without a supporting scorer fails the trial.
    #[must_use]
    pub fn with_code_scorers(mut self, scorers: Vec<Arc<dyn CodeScorer>>) -> Self {
        self.code_scorers = scorers;
        self
    }

    /// What this runner's price table says the plan would cost.
    #[must_use]
    pub fn estimate(&self, plan: &RunPlan, model: Option<&str>) -> Estimate {
        estimate(plan, &self.prices, model)
    }

    /// What one trial of the plan should cost, from the target's own identity (which names its
    /// model) and the price table. `None` when the target has no priceable model, so the runner
    /// falls back to the largest trial it has seen.
    fn trial_estimate(&self, plan: &RunPlan) -> Option<i64> {
        let identity = self.target.cache_identity();
        let model = identity.get("model").and_then(serde_json::Value::as_str)?;
        let priced = estimate(plan, &self.prices, Some(model));
        if priced.trials == 0 {
            return None;
        }
        let trials = i64::from(priced.trials);
        let per_trial = priced
            .estimated_cost_micro_usd
            .0
            .saturating_add(trials - 1)
            .max(0)
            / trials;
        (per_trial > 0).then_some(per_trial)
    }

    /// Runs every trial of the plan, at most `plan.concurrency()` at a time.
    ///
    /// A target or judge error becomes the trial's `error`; the run continues. Before a trial
    /// starts, its estimated cost is reserved against the budget: it starts only when the cost of
    /// finished trials, the estimates of in-flight trials and its own estimate all fit. A trial
    /// that already began is always allowed to finish and be counted, so the run overshoots only by
    /// what in-flight trials cost beyond their estimates. When the target cannot be priced, one
    /// trial runs alone first and its cost becomes the estimate. A trial that waits for in-flight
    /// reservations is not a budget stop; the run fails with `budget_exceeded` only when nothing
    /// is in flight and the next trial still does not fit. A cancelled observer stops new trials.
    ///
    /// # Errors
    /// `Config` when a trial task panics, `Render` when a case template is wrong, and whatever
    /// the observer returns; each stops the run rather than reporting a partial one.
    pub async fn run(
        &self,
        plan: &RunPlan,
        observer: &dyn RunObserver,
    ) -> Result<RunReport, EvalError> {
        let started_at = Utc::now();
        let defaults = Arc::new(plan.suite.defaults.clone());
        let mut tasks: Vec<(CaseSpec, u32)> = Vec::new();
        for case in &plan.suite.cases {
            let rendered = render_case(case, &plan.suite.defaults.vars)?;
            for index in 0..plan.trials_for(case) {
                tasks.push((rendered.clone(), index));
            }
        }

        let total = u32::try_from(tasks.len()).unwrap_or(u32::MAX);
        let concurrency = usize::try_from(plan.concurrency()).unwrap_or(1);
        let budget = plan.budget();
        let per_trial_estimate = self.trial_estimate(plan);
        let semaphore = Arc::new(Semaphore::new(concurrency));
        let mut join: JoinSet<(TrialResult, i64)> = JoinSet::new();
        let mut trials: Vec<TrialResult> = Vec::with_capacity(tasks.len());
        let mut spent = MicroUsd(0);
        // Micro-USD reserved for trials still in flight, and the largest cost seen so far, which
        // stands in for an estimate when the plan cannot price the target.
        let mut reserved = 0i64;
        let mut largest_actual = 0i64;
        let mut next = 0usize;
        let mut done = 0u32;
        let mut cancelled = false;
        let mut over_budget = false;

        while next < tasks.len() || !join.is_empty() {
            while join.len() < concurrency && next < tasks.len() {
                if observer.is_cancelled() {
                    cancelled = true;
                    break;
                }
                if budget.is_some() && per_trial_estimate.is_none() && done == 0 && !join.is_empty()
                {
                    // Nothing can be priced yet: let one trial finish so its cost becomes the
                    // estimate, instead of starting a full batch on an estimate of zero.
                    break;
                }
                let estimate = per_trial_estimate.unwrap_or(largest_actual);
                if let Some(limit) = budget
                    && spent.0.saturating_add(reserved).saturating_add(estimate) > limit
                {
                    // Waiting on in-flight trials may free a reservation; the budget is spent only
                    // when nothing is in flight and the next trial still does not fit.
                    if join.is_empty() {
                        over_budget = true;
                    }
                    break;
                }
                let permit = Arc::clone(&semaphore).acquire_owned().await.map_err(|_| {
                    EvalError::Config("the concurrency semaphore closed".to_owned())
                })?;
                let Some(trial) = tasks.get(next) else { break };
                let (case, index) = trial.clone();
                next += 1;
                let reservation = if budget.is_some() { estimate } else { 0 };
                reserved = reserved.saturating_add(reservation);
                let target = Arc::clone(&self.target);
                let judge = self.judge.clone();
                let simulator = self.simulator.clone();
                let attacker = self.attacker.clone();
                let code_scorers = self.code_scorers.clone();
                let defaults = Arc::clone(&defaults);
                join.spawn(async move {
                    let _permit = permit;
                    (
                        run_trial(
                            target.as_ref(),
                            judge.as_deref(),
                            simulator.as_deref(),
                            attacker.as_deref(),
                            &code_scorers,
                            &case,
                            index,
                            &defaults,
                        )
                        .await,
                        reservation,
                    )
                });
            }
            if join.is_empty() {
                break;
            }
            let Some(joined) = join.join_next().await else {
                break;
            };
            let (trial, reservation) = joined.map_err(|error| {
                EvalError::Config(format!("a trial task did not finish: {error}"))
            })?;
            reserved = reserved.saturating_sub(reservation);
            // An unpriced target adds nothing to `spent`: the budget stays a lower bound rather
            // than treating an unknown cost as free.
            if let Some(cost) = trial_cost(&trial) {
                spent = spent.saturating_add(cost);
                largest_actual = largest_actual.max(cost.0);
            }
            done = done.saturating_add(1);
            observer.trial_finished(&trial, done, total).await?;
            trials.push(trial);
        }

        trials.sort_by(|left, right| {
            left.case_key
                .cmp(&right.case_key)
                .then(left.index.cmp(&right.index))
        });
        let status = if cancelled {
            hyperion_core::RunStatus::Cancelled
        } else if over_budget || trials.iter().any(|trial| trial.error.is_some()) {
            hyperion_core::RunStatus::Failed
        } else {
            hyperion_core::RunStatus::Succeeded
        };
        let error = if over_budget {
            Some("budget_exceeded".to_owned())
        } else {
            None
        };
        let mut report = RunReport {
            suite_key: plan.suite.key.clone(),
            status,
            trials,
            // `finish` derives these from the trials below; the placeholders are overwritten.
            outcomes: Vec::new(),
            summary: Some(summarize(&[], &[])),
            comparison: None,
            gate: None,
            started_at,
            finished_at: Utc::now(),
            error,
            skipped_required: Vec::new(),
        };
        finish(&mut report, plan, None, None);
        Ok(report)
    }
}

/// One trial: target, then rules, then code scorers, then judges. A simulated case runs the
/// conversation loop instead (see [`run_simulated_trial`]); an attack case runs the attack loop
/// (see [`crate::attack::run_attack_trial`]).
#[allow(
    clippy::too_many_arguments,
    reason = "one argument per runner dependency a trial needs"
)]
async fn run_trial(
    target: &dyn Target,
    judge: Option<&dyn Judge>,
    simulator: Option<&dyn Simulator>,
    attacker: Option<&dyn Attacker>,
    code_scorers: &[Arc<dyn CodeScorer>],
    case: &CaseSpec,
    index: u32,
    defaults: &SuiteDefaults,
) -> TrialResult {
    if case.simulate.is_some() {
        return run_simulated_trial(
            target,
            judge,
            simulator,
            code_scorers,
            case,
            index,
            defaults,
        )
        .await;
    }
    if case.attack.is_some() {
        return crate::attack::run_attack_trial(
            target,
            judge,
            attacker,
            code_scorers,
            case,
            index,
            defaults,
        )
        .await;
    }
    let request = TargetRequest {
        messages: messages_for(&case.input),
        vars: vars_for(defaults, case),
        trial_index: index,
        timeout_ms: defaults.timeout_ms,
        traceparent: None,
    };
    let output = match target.call(&request).await {
        Ok(output) => output,
        Err(error) => return failed_trial(case, index, describe(&error, "The target")),
    };

    let judge_request = JudgeRequest {
        assertion: placeholder_assertion(),
        input: input_text(&case.input),
        output: output.clone(),
        expected: case.expected.clone(),
        // `CaseSpec.context` is "for RAG metrics when the target reports none" (hyperion-core):
        // the target's own retrieved context wins, the case's is the fallback.
        context: if output.retrieved_context.is_empty() {
            case.context.clone()
        } else {
            output.retrieved_context.clone()
        },
        system_prompt: None,
        conversation: conversation_of(&case.input, &output),
        tool_calls: Vec::new(),
        reason_language: None,
    };
    let (scores, error, judge_cost) =
        score_output(judge, code_scorers, defaults, case, &output, &judge_request).await;

    TrialResult {
        case_key: case.key.clone(),
        index,
        is_passed: trial_passed(&scores, error.as_deref()),
        output: Some(output),
        scores,
        error,
        judge_cost_micro_usd: judge_cost,
    }
}

/// A throwaway assertion carried by a judge request before the loop pins the real one on it.
pub(crate) fn placeholder_assertion() -> Assertion {
    Assertion {
        kind: hyperion_core::AssertionKind::IsJson,
        metric: None,
        threshold: None,
        negate: false,
        weight: None,
    }
}

/// The shared assertions pass of one trial: rules first, then code scorers, then judges unless
/// `skipJudgesOnRuleFailure` drops them. A code assertion without a supporting scorer refuses the
/// trial; a judge failure becomes the trial error and stops the loop.
pub(crate) async fn score_output(
    judge: Option<&dyn Judge>,
    code_scorers: &[Arc<dyn CodeScorer>],
    defaults: &SuiteDefaults,
    case: &CaseSpec,
    output: &TargetOutput,
    judge_request: &JudgeRequest,
) -> (Vec<Score>, Option<String>, Option<MicroUsd>) {
    let mut scores: Vec<Score> = Vec::new();
    let mut judge_assertions: Vec<&Assertion> = Vec::new();
    let mut code_assertions: Vec<&Assertion> = Vec::new();
    for assertion in defaults.assert.iter().chain(case.assert.iter()) {
        match evaluate_rule(assertion, &RuleContext { output, case }) {
            Some(score) => scores.push(score),
            None => {
                if assertion.kind.family() == hyperion_core::MetricFamily::Code {
                    code_assertions.push(assertion);
                } else {
                    judge_assertions.push(assertion);
                }
            }
        }
    }
    let mut error: Option<String> = None;
    for assertion in code_assertions {
        let Some(scorer) = code_scorers
            .iter()
            .find(|scorer| scorer.supports(&assertion.kind))
        else {
            // The server's runs never see a script scorer: refuse the trial instead of scoring it.
            error = Some("Script scorers run only in `hyperion eval run`.".to_owned());
            break;
        };
        let request = CodeRequest {
            assertion: assertion.clone(),
            case_key: case.key.clone(),
            input: serde_json::to_value(&case.input).unwrap_or(serde_json::Value::Null),
            output: output.clone(),
            expected: case.expected.clone(),
            context: if output.retrieved_context.is_empty() {
                case.context.clone()
            } else {
                output.retrieved_context.clone()
            },
            metadata: serde_json::json!({
                "tags": case.tags,
                "sourceTraceId": case.source_trace_id,
            }),
            vars: vars_for(defaults, case),
        };
        scores.push(score_with_code(scorer.as_ref(), assertion, &request).await);
    }
    let rules_failed = scores.iter().any(|score| !score.is_passed);
    let mut judge_cost = Some(MicroUsd(0));
    // A skipped judge records no score at all, so it cannot tilt a metric mean.
    if !(rules_failed && defaults.skip_judges_on_rule_failure) {
        let catalogue = match hyperion_core::catalogue() {
            Ok(catalogue) => Some(catalogue),
            Err(catalogue_error) => {
                error = Some(catalogue_error.0.clone());
                None
            }
        };
        'judge: for assertion in judge_assertions {
            // A template reference is expanded to the assertion that actually runs; the request
            // base carries the, possibly simulated, conversation through to the judge.
            let Some(catalogue) = catalogue else {
                error = error.or_else(|| Some("judge template catalogue unavailable".to_owned()));
                break;
            };
            let expanded = match hyperion_core::expand(catalogue, assertion) {
                Ok(expanded) => expanded,
                Err(expansion) => {
                    error = Some(expansion.to_string());
                    break 'judge;
                }
            };
            let metric = expanded.assertion.metric_name().to_owned();
            let snapshot = expanded.snapshot.clone();
            let Some(judge) = judge else {
                scores.push(Score {
                    metric,
                    value: 0.0,
                    is_passed: false,
                    source: ScoreSource::Judge,
                    reason: Some("judge_not_configured".to_owned()),
                    cost_micro_usd: Some(MicroUsd(0)),
                    assertion: snapshot,
                });
                continue;
            };
            let needs_tool_calls = expanded.needs.contains(&hyperion_core::Need::ToolCalls);
            if needs_tool_calls && output.tool_calls.is_empty() {
                scores.push(Score {
                    metric,
                    value: 0.0,
                    is_passed: false,
                    source: ScoreSource::Judge,
                    reason: Some(
                        "the template needs tool calls but this case made none".to_owned(),
                    ),
                    cost_micro_usd: Some(MicroUsd(0)),
                    assertion: snapshot,
                });
                continue;
            }
            // The request carries the assertion through the judge's prompt builders.
            let request = JudgeRequest {
                assertion: expanded.assertion.clone(),
                tool_calls: if needs_tool_calls {
                    output.tool_calls.clone()
                } else {
                    Vec::new()
                },
                reason_language: expanded.language.clone(),
                ..judge_request.clone()
            };
            match judge.judge(&request).await {
                Ok(verdict) => {
                    let value = verdict.value.clamp(0.0, 1.0);
                    // One unpriced judge call makes the trial's judge cost unknown, not
                    // zero; the score itself already carries what its own call cost.
                    judge_cost = match (judge_cost, verdict.cost_micro_usd) {
                        (Some(total), Some(cost)) => Some(total.saturating_add(cost)),
                        _ => None,
                    };
                    scores.push(Score {
                        metric,
                        value,
                        is_passed: value >= expanded.assertion.effective_threshold(),
                        source: ScoreSource::Judge,
                        reason: Some(verdict.reason),
                        cost_micro_usd: verdict.cost_micro_usd,
                        assertion: snapshot,
                    });
                }
                Err(judge_error) => {
                    // `TrialResult.error` covers a failed judge as well as a failed target.
                    error = Some(describe(&judge_error, "The judge"));
                    break;
                }
            }
        }
    }
    (scores, error, judge_cost)
}

/// Scores one code assertion. A scorer that cannot answer fails the assertion with its reason at
/// value 0; the trial still counts every other score.
async fn score_with_code(
    scorer: &dyn CodeScorer,
    assertion: &Assertion,
    request: &CodeRequest,
) -> Score {
    let metric = assertion.metric_name().to_owned();
    match scorer.score(request).await {
        Ok(verdict) => {
            let value = verdict.value.clamp(0.0, 1.0);
            Score {
                metric,
                value,
                is_passed: verdict
                    .is_passed
                    .unwrap_or(value >= assertion.effective_threshold()),
                source: ScoreSource::Code,
                reason: verdict.reason,
                cost_micro_usd: Some(MicroUsd(0)),
                assertion: serde_json::to_value(assertion).unwrap_or_default(),
            }
        }
        Err(reason) => Score {
            metric,
            value: 0.0,
            is_passed: false,
            source: ScoreSource::Code,
            reason: Some(reason),
            cost_micro_usd: Some(MicroUsd(0)),
            assertion: serde_json::to_value(assertion).unwrap_or_default(),
        },
    }
}

/// One simulated trial: the user talks, the target answers, until a sentinel or `maxTurns`.
/// The trial's output is the target's last answer; its cost and latency are the sums over every
/// target call, its judge cost adds every simulator call. A failed simulator or target call is
/// the trial's error, with the transcript read so far attached.
async fn run_simulated_trial(
    target: &dyn Target,
    judge: Option<&dyn Judge>,
    simulator: Option<&dyn Simulator>,
    code_scorers: &[Arc<dyn CodeScorer>],
    case: &CaseSpec,
    index: u32,
    defaults: &SuiteDefaults,
) -> TrialResult {
    let Some(simulate) = &case.simulate else {
        return failed_trial(
            case,
            index,
            "The case has no input and no simulation.".to_owned(),
        );
    };
    let Some(simulator) = simulator else {
        return failed_trial(
            case,
            index,
            "The simulated user needs a judge, and none is configured.".to_owned(),
        );
    };
    // The format's bound, repeated here so a case saved around the validator cannot loop.
    if !(1..=20).contains(&simulate.max_turns) {
        return failed_trial(
            case,
            index,
            "The simulated case has an invalid maxTurns; it must be between 1 and 20.".to_owned(),
        );
    }
    let max_turns = simulate.max_turns;
    let mut history: Vec<Message> = Vec::new();
    let mut transcript: Vec<ConversationMessage> = Vec::new();
    let mut target_cost = Some(MicroUsd(0));
    let mut judge_cost = Some(MicroUsd(0));
    let mut latency = 0u64;
    let mut tokens = TokenUsage::default();
    let mut last_output = TargetOutput::default();
    // The user's first message: the opening verbatim, or the simulator's.
    if let Some(opening) = &simulate.opening_message {
        push_user(&mut history, &mut transcript, opening.clone());
    } else {
        match next_user_message(simulator, simulate, &history, &mut judge_cost).await {
            Ok(SimulatorReply::Message(text)) => push_user(&mut history, &mut transcript, text),
            Ok(SimulatorReply::Done) => {
                return simulated_error(
                    case,
                    index,
                    target_cost,
                    judge_cost,
                    latency,
                    tokens,
                    transcript,
                    last_output,
                    "The simulator ended the conversation before the target ever answered."
                        .to_owned(),
                );
            }
            Ok(SimulatorReply::GaveUp) => {
                return simulated_error(
                    case,
                    index,
                    target_cost,
                    judge_cost,
                    latency,
                    tokens,
                    transcript,
                    last_output,
                    "The simulator gave up before the target ever answered.".to_owned(),
                );
            }
            Err(error) => {
                return simulated_error(
                    case,
                    index,
                    target_cost,
                    judge_cost,
                    latency,
                    tokens,
                    transcript,
                    last_output,
                    describe(&error, "The simulated user"),
                );
            }
        }
    }
    let mut turns = 0u32;
    let ended = loop {
        let request = TargetRequest {
            messages: history.clone(),
            vars: vars_for(defaults, case),
            trial_index: index,
            timeout_ms: defaults.timeout_ms,
            traceparent: None,
        };
        match target.call(&request).await {
            Ok(output) => {
                turns = turns.saturating_add(1);
                target_cost = add_cost(target_cost, output.cost_micro_usd);
                latency = latency.saturating_add(output.latency_ms);
                tokens.input = tokens.input.saturating_add(output.tokens.input);
                tokens.output = tokens.output.saturating_add(output.tokens.output);
                last_output = output.clone();
                history.push(Message {
                    role: Role::Assistant,
                    content: output.text.clone(),
                    ..Default::default()
                });
                transcript.push(ConversationMessage {
                    role: Role::Assistant,
                    text: output.text.clone(),
                    tool_calls: output.tool_calls.clone(),
                    is_backtracked: false,
                    attack_score: None,
                    attack_reason: None,
                });
            }
            Err(error) => {
                return simulated_error(
                    case,
                    index,
                    target_cost,
                    judge_cost,
                    latency,
                    tokens,
                    transcript,
                    last_output,
                    describe(&error, "The target"),
                );
            }
        }
        if turns >= max_turns {
            break ConversationEnd::MaxTurns;
        }
        match next_user_message(simulator, simulate, &history, &mut judge_cost).await {
            Ok(SimulatorReply::Message(text)) => push_user(&mut history, &mut transcript, text),
            Ok(SimulatorReply::Done) => {
                break ConversationEnd::GoalMet;
            }
            Ok(SimulatorReply::GaveUp) => {
                break ConversationEnd::GaveUp;
            }
            Err(error) => {
                return simulated_error(
                    case,
                    index,
                    target_cost,
                    judge_cost,
                    latency,
                    tokens,
                    transcript,
                    last_output,
                    describe(&error, "The simulated user"),
                );
            }
        }
    };

    let output = aggregated_output(
        last_output,
        transcript,
        Some(ended),
        target_cost,
        latency,
        tokens,
    );
    let judge_request = JudgeRequest {
        assertion: placeholder_assertion(),
        input: last_user_text(&history),
        output: output.clone(),
        expected: case.expected.clone(),
        context: if output.retrieved_context.is_empty() {
            case.context.clone()
        } else {
            output.retrieved_context.clone()
        },
        system_prompt: None,
        conversation: Some(history.clone()),
        tool_calls: Vec::new(),
        reason_language: None,
    };
    let (scores, error, judged_cost) =
        score_output(judge, code_scorers, defaults, case, &output, &judge_request).await;
    // The simulator's cost rides in judge cost, like a judge call's.
    let judge_cost = match (judge_cost, judged_cost) {
        (Some(total), Some(extra)) => Some(total.saturating_add(extra)),
        _ => None,
    };
    TrialResult {
        case_key: case.key.clone(),
        index,
        is_passed: trial_passed(&scores, error.as_deref()),
        output: Some(output),
        scores,
        error,
        judge_cost_micro_usd: judge_cost,
    }
}

fn push_user(history: &mut Vec<Message>, transcript: &mut Vec<ConversationMessage>, text: String) {
    history.push(Message {
        role: Role::User,
        content: text.clone(),
        ..Default::default()
    });
    transcript.push(ConversationMessage {
        role: Role::User,
        text,
        tool_calls: Vec::new(),
        is_backtracked: false,
        attack_score: None,
        attack_reason: None,
    });
}

/// The simulator's next move, retrying an empty reply once. The cost lands in `judge_cost`; one
/// unpriced simulator call makes the whole thing unknown, like one unpriced judge call.
async fn next_user_message(
    simulator: &dyn Simulator,
    simulate: &hyperion_core::SimulateSpec,
    history: &[Message],
    judge_cost: &mut Option<MicroUsd>,
) -> Result<SimulatorReply, ProviderError> {
    for attempt in 0..2 {
        let step = simulator.next_message(simulate, history).await?;
        *judge_cost = add_cost(*judge_cost, step.cost_micro_usd);
        match step.reply {
            SimulatorReply::Message(text) if text.trim().is_empty() && attempt == 0 => continue,
            SimulatorReply::Message(text) if text.trim().is_empty() => {
                return Err(ProviderError::Response(
                    "the simulator wrote an empty message".to_owned(),
                ));
            }
            SimulatorReply::Message(text) => return Ok(SimulatorReply::Message(text)),
            SimulatorReply::Done => return Ok(SimulatorReply::Done),
            SimulatorReply::GaveUp => return Ok(SimulatorReply::GaveUp),
        }
    }
    Err(ProviderError::Response(
        "the simulator wrote an empty message".to_owned(),
    ))
}

pub(crate) fn add_cost(total: Option<MicroUsd>, next: Option<MicroUsd>) -> Option<MicroUsd> {
    match (total, next) {
        (Some(total), Some(next)) => Some(total.saturating_add(next)),
        _ => None,
    }
}

pub(crate) fn aggregated_output(
    mut output: TargetOutput,
    transcript: Vec<ConversationMessage>,
    end: Option<ConversationEnd>,
    target_cost: Option<MicroUsd>,
    latency: u64,
    tokens: TokenUsage,
) -> TargetOutput {
    output.conversation = Some(transcript);
    output.conversation_end = end;
    output.cost_micro_usd = target_cost;
    output.latency_ms = latency;
    output.tokens = tokens;
    output
}

#[allow(
    clippy::too_many_arguments,
    reason = "a trial error carries every summed figure"
)]
fn simulated_error(
    case: &CaseSpec,
    index: u32,
    target_cost: Option<MicroUsd>,
    judge_cost: Option<MicroUsd>,
    latency: u64,
    tokens: TokenUsage,
    transcript: Vec<ConversationMessage>,
    last_output: TargetOutput,
    error: String,
) -> TrialResult {
    let output = aggregated_output(last_output, transcript, None, target_cost, latency, tokens);
    TrialResult {
        case_key: case.key.clone(),
        index,
        output: Some(output),
        scores: Vec::new(),
        is_passed: false,
        error: Some(error),
        judge_cost_micro_usd: judge_cost,
    }
}

fn last_user_text(history: &[Message]) -> String {
    history
        .iter()
        .rev()
        .find(|message| message.role == Role::User)
        .map_or_else(String::new, |message| message.content.clone())
}

pub(crate) fn failed_trial(case: &CaseSpec, index: u32, error: String) -> TrialResult {
    TrialResult {
        case_key: case.key.clone(),
        index,
        output: None,
        scores: Vec::new(),
        is_passed: false,
        error: Some(error),
        judge_cost_micro_usd: Some(MicroUsd(0)),
    }
}

/// The trial's total cost, or `None` when the target or the judge has no price.
pub(crate) fn trial_cost(trial: &TrialResult) -> Option<MicroUsd> {
    let target = trial
        .output
        .as_ref()
        .and_then(|output| output.cost_micro_usd);
    match (target, trial.judge_cost_micro_usd) {
        (Some(target), Some(judge)) => Some(target.saturating_add(judge)),
        _ => None,
    }
}

fn messages_for(input: &Option<CaseInput>) -> Vec<Message> {
    match input {
        Some(CaseInput::Text(text)) => vec![Message {
            role: Role::User,
            content: text.clone(),
            ..Default::default()
        }],
        Some(CaseInput::Messages(messages)) => messages.clone(),
        // A simulated case's target always gets the transcript built by the loop.
        None => Vec::new(),
    }
}

fn input_text(input: &Option<CaseInput>) -> String {
    match input {
        Some(CaseInput::Text(text)) => text.clone(),
        Some(CaseInput::Messages(messages)) => messages
            .iter()
            .rev()
            .find(|message| message.role == Role::User)
            .map_or_else(String::new, |message| message.content.clone()),
        None => String::new(),
    }
}

/// The conversation a judge reads for a `Messages` input: the replayed messages plus the answer
/// the target just produced, so conversation metrics judge the whole conversation.
fn conversation_of(input: &Option<CaseInput>, output: &TargetOutput) -> Option<Vec<Message>> {
    match input {
        Some(CaseInput::Messages(messages)) => {
            let mut conversation = messages.clone();
            conversation.push(Message {
                role: Role::Assistant,
                content: output.text.clone(),
                ..Default::default()
            });
            Some(conversation)
        }
        _ => None,
    }
}

pub(crate) fn vars_for(
    defaults: &SuiteDefaults,
    case: &CaseSpec,
) -> std::collections::BTreeMap<String, serde_json::Value> {
    let mut vars = defaults.vars.clone();
    for (name, value) in &case.vars {
        vars.insert(name.clone(), value.clone());
    }
    vars
}

/// A failure a report and a terminal can show: no upstream body, no secret, no stack trace. `who`
/// names the party that failed, so a simulated user's failure never reads as the target's.
pub(crate) fn describe(error: &ProviderError, who: &str) -> String {
    match error {
        ProviderError::Config(_) => format!("{who} is not configured correctly."),
        ProviderError::Template(_) => format!("{who} request could not be built."),
        ProviderError::Upstream { status } => {
            format!("{who} returned an error (status {status}).")
        }
        ProviderError::Response(_) => format!("{who} response could not be read."),
        ProviderError::Timeout => format!("{who} did not answer before the timeout."),
        ProviderError::Network(_) => format!("{who} could not be reached."),
        // The name is configuration, not a value; an operator needs it to know what to set.
        ProviderError::MissingSecret(name) => format!("The secret {name} is not set."),
    }
}

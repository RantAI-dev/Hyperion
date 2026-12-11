//! The runner: one trial per (case, index), targets and judges called, rules scored first.
use std::sync::Arc;

use chrono::Utc;
use hyperion_core::{
    Assertion, CaseInput, CaseSpec, Message, MicroUsd, Role, RuleContext, Score, ScoreSource,
    SuiteDefaults, TargetOutput, TrialResult, evaluate_rule, render_case, summarize, trial_passed,
};
use hyperion_providers::{
    CodeRequest, CodeScorer, Judge, JudgeRequest, PriceTable, ProviderError, Target, TargetRequest,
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
            prices,
            code_scorers: Vec::new(),
        }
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
                let code_scorers = self.code_scorers.clone();
                let defaults = Arc::clone(&defaults);
                join.spawn(async move {
                    let _permit = permit;
                    (
                        run_trial(
                            target.as_ref(),
                            judge.as_deref(),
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

/// One trial: target, then rules, then code scorers, then judges.
async fn run_trial(
    target: &dyn Target,
    judge: Option<&dyn Judge>,
    code_scorers: &[Arc<dyn CodeScorer>],
    case: &CaseSpec,
    index: u32,
    defaults: &SuiteDefaults,
) -> TrialResult {
    let request = TargetRequest {
        messages: messages_for(&case.input),
        vars: vars_for(defaults, case),
        trial_index: index,
        timeout_ms: defaults.timeout_ms,
        traceparent: None,
    };
    let output = match target.call(&request).await {
        Ok(output) => output,
        Err(error) => return failed_trial(case, index, describe(&error)),
    };

    let mut scores: Vec<Score> = Vec::new();
    let mut judge_assertions: Vec<&Assertion> = Vec::new();
    let mut code_assertions: Vec<&Assertion> = Vec::new();
    for assertion in defaults.assert.iter().chain(case.assert.iter()) {
        match evaluate_rule(
            assertion,
            &RuleContext {
                output: &output,
                case,
            },
        ) {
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
        for assertion in judge_assertions {
            match score_with_judge(judge, assertion, case, &output).await {
                Ok(score) => {
                    // One unpriced judge call makes the trial's judge cost unknown, not zero; the
                    // score itself already carries what its own call cost.
                    judge_cost = match (judge_cost, score.cost_micro_usd) {
                        (Some(total), Some(cost)) => Some(total.saturating_add(cost)),
                        _ => None,
                    };
                    scores.push(score);
                }
                Err(message) => {
                    // `TrialResult.error` covers a failed judge as well as a failed target.
                    error = Some(message);
                    break;
                }
            }
        }
    }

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

/// Scores one judge assertion. A template reference is expanded first; without a judge the
/// assertion fails with `judge_not_configured`; a judge that could not answer returns its
/// message, which becomes the trial's error.
async fn score_with_judge(
    judge: Option<&dyn Judge>,
    assertion: &Assertion,
    case: &CaseSpec,
    output: &TargetOutput,
) -> Result<Score, String> {
    let catalogue = hyperion_core::catalogue().map_err(|error| error.0.clone())?;
    let expanded =
        hyperion_core::expand(catalogue, assertion).map_err(|error| error.to_string())?;
    let metric = expanded.assertion.metric_name().to_owned();
    let snapshot = expanded.snapshot.clone();
    let Some(judge) = judge else {
        return Ok(Score {
            metric,
            value: 0.0,
            is_passed: false,
            source: ScoreSource::Judge,
            reason: Some("judge_not_configured".to_owned()),
            cost_micro_usd: Some(MicroUsd(0)),
            assertion: snapshot,
        });
    };
    let needs_tool_calls = expanded.needs.contains(&hyperion_core::Need::ToolCalls);
    if needs_tool_calls && output.tool_calls.is_empty() {
        return Ok(Score {
            metric,
            value: 0.0,
            is_passed: false,
            source: ScoreSource::Judge,
            reason: Some("the template needs tool calls but this case made none".to_owned()),
            cost_micro_usd: Some(MicroUsd(0)),
            assertion: snapshot,
        });
    }
    let request = JudgeRequest {
        assertion: expanded.assertion.clone(),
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
        tool_calls: if needs_tool_calls {
            output.tool_calls.clone()
        } else {
            Vec::new()
        },
        reason_language: expanded.language,
    };
    match judge.judge(&request).await {
        Ok(verdict) => {
            let value = verdict.value.clamp(0.0, 1.0);
            Ok(Score {
                metric,
                value,
                is_passed: value >= expanded.assertion.effective_threshold(),
                source: ScoreSource::Judge,
                reason: Some(verdict.reason),
                cost_micro_usd: verdict.cost_micro_usd,
                assertion: snapshot,
            })
        }
        Err(error) => Err(describe(&error)),
    }
}

fn failed_trial(case: &CaseSpec, index: u32, error: String) -> TrialResult {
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

fn messages_for(input: &CaseInput) -> Vec<Message> {
    match input {
        CaseInput::Text(text) => vec![Message {
            role: Role::User,
            content: text.clone(),
        }],
        CaseInput::Messages(messages) => messages.clone(),
    }
}

fn input_text(input: &CaseInput) -> String {
    match input {
        CaseInput::Text(text) => text.clone(),
        CaseInput::Messages(messages) => messages
            .iter()
            .rev()
            .find(|message| message.role == Role::User)
            .map_or_else(String::new, |message| message.content.clone()),
    }
}

fn vars_for(
    defaults: &SuiteDefaults,
    case: &CaseSpec,
) -> std::collections::BTreeMap<String, serde_json::Value> {
    let mut vars = defaults.vars.clone();
    for (name, value) in &case.vars {
        vars.insert(name.clone(), value.clone());
    }
    vars
}

/// A failure a report and a terminal can show: no upstream body, no secret, no stack trace.
fn describe(error: &ProviderError) -> String {
    match error {
        ProviderError::Config(_) => "The target is not configured correctly.".to_owned(),
        ProviderError::Template(_) => "The target request could not be built.".to_owned(),
        ProviderError::Upstream { status } => {
            format!("The target returned an error (status {status}).")
        }
        ProviderError::Response(_) => "The target response could not be read.".to_owned(),
        ProviderError::Timeout => "The target did not answer before the timeout.".to_owned(),
        ProviderError::Network(_) => "The target could not be reached.".to_owned(),
        // The name is configuration, not a value; an operator needs it to know what to set.
        ProviderError::MissingSecret(name) => format!("The secret {name} is not set."),
    }
}

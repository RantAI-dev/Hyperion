//! `online_eval`: score one production trace with every matching online evaluator, on a
//! deterministic sample so a trace either always or never counts for an evaluator.
//!
//! The trace, its evaluators and their judges are read in one transaction, the judges are called
//! with no transaction open, and the scores are written in a second one that re-checks the job's
//! lease. A judge call can take seconds; holding a tenant transaction across it would pin a
//! connection and block the rows the judge is scoring.
use std::collections::BTreeMap;

use hyperion_core::{
    Assertion, CaseInput, CaseSpec, Message, MetricFamily, MicroUsd, RuleContext, Score,
    ScoreSource, TargetOutput, evaluate_rule,
};
use hyperion_db::models::library::Judge;
use hyperion_db::models::monitor::OnlineEvaluator;
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::models::trace::Trace;
use hyperion_db::repo::{judges, online_evaluators, scores, traces};
use hyperion_providers::JudgeRequest;
use hyperion_providers::{CodeRequest, CodeScorer, HttpCodeScorer, ProviderError};
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::JobError;
use crate::payloads;
use crate::secrets::Resolver;
use crate::worker::Worker;

use super::eval_run::{check_lease, secrets_for};

/// One evaluator's verdict, ready to store.
pub(super) struct Scored {
    pub evaluator_id: Uuid,
    pub score: Score,
    pub judge_id: Option<Uuid>,
    pub cost_micro_usd: Option<i64>,
}

/// Handles one `online_eval` job: a single trace, or a whole session once it is idle.
///
/// # Errors
/// What the trace or session scorer refused.
pub async fn handle(worker: &Worker, job: &ClaimedJob) -> Result<(), JobError> {
    let payload = payloads::online_eval(&job.payload)?;
    match (payload.trace_row_id, payload.session_id) {
        (Some(trace_row_id), None) => handle_trace(worker, job, trace_row_id).await,
        (None, Some(session_id)) => super::session_eval::handle(worker, job, &session_id).await,
        _ => Err(JobError::broken(
            "the online_eval payload names exactly one trace or session",
        )),
    }
}

/// Scores one production trace with every matching trace-scoped evaluator.
async fn handle_trace(
    worker: &Worker,
    job: &ClaimedJob,
    trace_row_id: Uuid,
) -> Result<(), JobError> {
    let org_id = job.org_id;

    let (trace, evaluators, secrets, default_judge, chosen) =
        read(worker, org_id, trace_row_id).await?;
    let output = output_for(&trace);
    let case = case_for(&trace);
    // Every evaluator's assertion is parsed once, then the HTTP scorer they may need is built.
    let mut parsed: Vec<Result<Assertion, JobError>> = Vec::new();
    for evaluator in &evaluators {
        parsed.push(payloads::assertion(&evaluator.assertion));
    }
    let ready: Vec<Assertion> = parsed
        .iter()
        .filter_map(|parsed| parsed.as_ref().ok().cloned())
        .collect();
    let code_scorer = HttpCodeScorer::new(
        worker.client.clone(),
        worker.config.egress.clone(),
        &secrets,
        &ready,
    )?;
    let mut failure: Option<JobError> = None;
    let mut scored: Vec<Scored> = Vec::new();
    for (evaluator, assertion_result) in evaluators.into_iter().zip(parsed) {
        if evaluator.scope != "trace" {
            continue;
        }
        if !matches_filter(&evaluator.filter, &trace) {
            continue;
        }
        if !sampled(&evaluator, &trace.trace_id) {
            continue;
        }
        let assertion = match assertion_result {
            Ok(assertion) => assertion,
            Err(error) => {
                failure = Some(error);
                break;
            }
        };
        let judge = chosen
            .get(&evaluator.id)
            .and_then(Option::as_ref)
            .or(default_judge.as_ref());
        let result = match assertion.kind.family() {
            MetricFamily::Judge => {
                score_with_judge(
                    worker,
                    judge,
                    &secrets,
                    trace.input.as_deref().unwrap_or_default(),
                    &output,
                    &assertion,
                    None,
                )
                .await
            }
            MetricFamily::Code => {
                Ok(score_with_code(&code_scorer, &assertion, &case, &output).await)
            }
            MetricFamily::Rule => evaluate_rule(
                &assertion,
                &RuleContext {
                    output: &output,
                    case: &case,
                },
            )
            .map(|score| (score, None, Some(0)))
            .ok_or_else(|| JobError::broken("the assertion is not a rule")),
        };
        match result {
            Ok((score, judge_id, cost_micro_usd)) => scored.push(Scored {
                evaluator_id: evaluator.id,
                score,
                judge_id,
                cost_micro_usd,
            }),
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    check_lease(&mut tx, job, worker).await?;
    for done in &scored {
        let new = scores::NewScore {
            org_id,
            project_id: trace.project_id,
            run_id: None,
            trial_id: None,
            trace_id: Some(&trace.trace_id),
            session_id: None,
            span_id: None,
            metric: &done.score.metric,
            value: done.score.value,
            is_passed: done.score.is_passed,
            source: done.score.source,
            reason: done.score.reason.as_deref(),
            judge_id: done.judge_id,
            user_id: None,
            online_evaluator_id: Some(done.evaluator_id),
            cost_micro_usd: done.cost_micro_usd,
            assertion: Some(&done.score.assertion),
        };
        scores::insert_if_absent(&mut tx, &new)
            .await
            .map_err(JobError::from)?;
    }
    tx.commit().await.map_err(JobError::from)?;
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Everything the judge calls need, read in one transaction that closes before the first call.
async fn read(
    worker: &Worker,
    org_id: Uuid,
    trace_row_id: Uuid,
) -> Result<
    (
        Trace,
        Vec<OnlineEvaluator>,
        Resolver,
        Option<Judge>,
        BTreeMap<Uuid, Option<Judge>>,
    ),
    JobError,
> {
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let trace = traces::get(&mut tx, org_id, trace_row_id)
        .await
        .map_err(JobError::from)?
        .ok_or_else(JobError::not_found)?;
    let evaluators = online_evaluators::list_enabled(&mut tx, org_id, trace.project_id)
        .await
        .map_err(JobError::from)?;
    let secrets = secrets_for(worker, &mut tx, org_id, trace.project_id).await?;
    let default_judge = judges::default_for_project(&mut tx, org_id, trace.project_id)
        .await
        .map_err(JobError::from)?;
    let mut chosen: BTreeMap<Uuid, Option<Judge>> = BTreeMap::new();
    for evaluator in &evaluators {
        if let Some(id) = evaluator.judge_id {
            let found = judges::get(&mut tx, org_id, id)
                .await
                .map_err(JobError::from)?;
            chosen.insert(evaluator.id, found);
        }
    }
    tx.commit().await.map_err(JobError::from)?;
    Ok((trace, evaluators, secrets, default_judge, chosen))
}

fn output_for(trace: &Trace) -> TargetOutput {
    TargetOutput {
        text: trace.output.clone().unwrap_or_default(),
        latency_ms: trace
            .duration_ms
            .and_then(|ms| u64::try_from(ms).ok())
            .unwrap_or(0),
        tokens: hyperion_core::TokenUsage {
            input: u64::try_from(trace.tokens_input).unwrap_or(0),
            output: u64::try_from(trace.tokens_output).unwrap_or(0),
        },
        cost_micro_usd: trace.cost_micro_usd.map(MicroUsd),
        trace_id: Some(trace.trace_id.clone()),
        ..TargetOutput::default()
    }
}

fn case_for(trace: &Trace) -> CaseSpec {
    CaseSpec {
        key: "online".to_owned(),
        description: None,
        input: Some(CaseInput::Text(trace.input.clone().unwrap_or_default())),
        simulate: None,
        attack: None,
        vars: BTreeMap::new(),
        expected: None,
        context: Vec::new(),
        assert: Vec::new(),
        tags: trace.tags.clone(),
        policy: hyperion_core::CasePolicy::Default,
        trials: None,
        source_trace_id: Some(trace.trace_id.clone()),
    }
}

/// `{ targetKey?, environment?, tags? }`; every present field must match.
pub(super) fn matches_filter(filter: &serde_json::Value, trace: &Trace) -> bool {
    if let Some(target) = filter.get("targetKey").and_then(serde_json::Value::as_str)
        && trace.target_key.as_deref() != Some(target)
    {
        return false;
    }
    if let Some(environment) = filter
        .get("environment")
        .and_then(serde_json::Value::as_str)
        && trace.environment.as_deref() != Some(environment)
    {
        return false;
    }
    if let Some(tags) = filter.get("tags").and_then(serde_json::Value::as_array) {
        for tag in tags.iter().filter_map(serde_json::Value::as_str) {
            if !trace.tags.iter().any(|present| present == tag) {
                return false;
            }
        }
    }
    true
}

/// sha256 of `(evaluatorId, subjectId)` mapped to `0.0..1.0`; the same pair always decides the same.
/// A trace evaluator uses the trace id, a session evaluator the session id.
pub(super) fn sampled(evaluator: &OnlineEvaluator, subject_id: &str) -> bool {
    if evaluator.sample_rate >= 1.0 {
        return true;
    }
    if evaluator.sample_rate <= 0.0 {
        return false;
    }
    let mut hasher = Sha256::new();
    hasher.update(evaluator.id.as_bytes());
    hasher.update(b":");
    hasher.update(subject_id.as_bytes());
    let digest = hasher.finalize();
    let mut bytes = [0_u8; 8];
    if let Some(head) = digest.get(..8) {
        bytes.copy_from_slice(head);
    }
    let value = u64::from_be_bytes(bytes);
    // Divide by 2^64 so the fraction is in [0, 1).
    #[allow(
        clippy::cast_precision_loss,
        reason = "the fraction only needs double precision"
    )]
    let fraction = value as f64 / (u64::MAX as f64 + 1.0);
    fraction < evaluator.sample_rate
}

/// Scores one code assertion on a production trace. A `script` here is refused like judges are
/// when none is configured: the evaluator was saved past the API, and only the CLI runs scripts.
pub(super) async fn score_with_code(
    scorer: &dyn CodeScorer,
    assertion: &Assertion,
    case: &CaseSpec,
    output: &TargetOutput,
) -> (Score, Option<Uuid>, Option<i64>) {
    let metric = assertion.metric_name().to_owned();
    let refused = |reason: String| {
        (
            Score {
                metric: metric.clone(),
                value: 0.0,
                is_passed: false,
                source: ScoreSource::Code,
                reason: Some(reason),
                cost_micro_usd: Some(MicroUsd(0)),
                assertion: serde_json::to_value(assertion).unwrap_or_default(),
            },
            None,
            Some(0),
        )
    };
    if !scorer.supports(&assertion.kind) {
        return refused("Script scorers run only in `hyperion eval run`.".to_owned());
    }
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
        vars: BTreeMap::new(),
    };
    match scorer.score(&request).await {
        Ok(verdict) => {
            let value = verdict.value.clamp(0.0, 1.0);
            (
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
                },
                None,
                Some(0),
            )
        }
        Err(reason) => refused(reason),
    }
}

pub(super) async fn score_with_judge(
    worker: &Worker,
    judge_row: Option<&Judge>,
    secrets: &Resolver,
    input: &str,
    output: &TargetOutput,
    assertion: &hyperion_core::Assertion,
    conversation: Option<&[Message]>,
) -> Result<(Score, Option<Uuid>, Option<i64>), JobError> {
    let catalogue = hyperion_core::catalogue().map_err(|error| {
        JobError::broken(format!("judge template catalogue unavailable: {}", error.0))
    })?;
    let expanded = hyperion_core::expand(catalogue, assertion)
        .map_err(|error| JobError::broken(format!("the assertion is not valid: {error}")))?;
    let Some(judge_row) = judge_row else {
        return Ok((
            Score {
                metric: expanded.assertion.metric_name().to_owned(),
                value: 0.0,
                is_passed: false,
                source: ScoreSource::Judge,
                reason: Some("judge_not_configured".to_owned()),
                cost_micro_usd: Some(MicroUsd(0)),
                assertion: expanded.snapshot.clone(),
            },
            None,
            Some(0),
        ));
    };
    let needs_tool_calls = expanded.needs.contains(&hyperion_core::Need::ToolCalls);
    if needs_tool_calls && output.tool_calls.is_empty() {
        return Ok((
            Score {
                metric: expanded.assertion.metric_name().to_owned(),
                value: 0.0,
                is_passed: false,
                source: ScoreSource::Judge,
                reason: Some("the template needs tool calls but this case made none".to_owned()),
                cost_micro_usd: Some(MicroUsd(0)),
                assertion: expanded.snapshot.clone(),
            },
            Some(judge_row.id),
            Some(0),
        ));
    }
    let judge = crate::judges::build_with_client(
        judge_row,
        secrets,
        worker.client.clone(),
        worker.config.egress.clone(),
        worker.prices().await?,
    )?;
    let verdict = judge
        .judge(&JudgeRequest {
            assertion: expanded.assertion.clone(),
            input: input.to_owned(),
            output: output.clone(),
            expected: None,
            context: Vec::new(),
            system_prompt: None,
            conversation: conversation.map(<[Message]>::to_vec),
            tool_calls: if needs_tool_calls {
                output.tool_calls.clone()
            } else {
                Vec::new()
            },
            reason_language: expanded.language,
        })
        .await
        .map_err(judge_failure)?;
    Ok((
        Score {
            metric: expanded.assertion.metric_name().to_owned(),
            value: verdict.value.clamp(0.0, 1.0),
            is_passed: verdict.value >= expanded.assertion.effective_threshold(),
            source: ScoreSource::Judge,
            reason: Some(verdict.reason),
            cost_micro_usd: verdict.cost_micro_usd,
            assertion: expanded.snapshot.clone(),
        },
        Some(judge_row.id),
        verdict.cost_micro_usd.map(|cost| cost.0),
    ))
}

/// A judge that refused the request will refuse it again, so it is terminal; timeouts, network
/// failures, 408, 429 and 5xx are worth another attempt (the job queue backs off).
fn judge_failure(error: ProviderError) -> JobError {
    match error {
        ProviderError::Upstream { status }
            if (400..500).contains(&status) && status != 408 && status != 429 =>
        {
            JobError::permanent("upstream_failed")
        }
        ProviderError::Response(_) => JobError::broken("the judge response could not be read"),
        other => JobError::from(other),
    }
}

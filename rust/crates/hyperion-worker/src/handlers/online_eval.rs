//! `online_eval`: score one production trace with every matching online evaluator, on a
//! deterministic sample so a trace either always or never counts for an evaluator.
use std::collections::BTreeMap;

use hyperion_core::{
    CaseInput, CaseSpec, MetricFamily, MicroUsd, RuleContext, Score, ScoreSource, TargetOutput,
    evaluate_rule,
};
use hyperion_db::models::monitor::{Judge, OnlineEvaluator};
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::models::trace::Trace;
use hyperion_db::repo::{judges, online_evaluators, scores, traces};
use hyperion_providers::JudgeRequest;
use sha2::{Digest, Sha256};
use uuid::Uuid;

use crate::error::JobError;
use crate::payloads;
use crate::secrets::Resolver;
use crate::worker::Worker;

use super::eval_run::secrets_for;

/// Handles one `online_eval` job.
///
/// # Errors
/// `not_found` when the trace is not this tenant's; a transient error when a judge call failed
/// after the scores before it were written.
pub async fn handle(worker: &Worker, job: &ClaimedJob) -> Result<(), JobError> {
    let payload = payloads::online_eval(&job.payload)?;
    let org_id = job.org_id;
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let trace = traces::get(&mut tx, org_id, payload.trace_row_id)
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

    let output = output_for(&trace);
    let case = case_for(&trace);
    let mut failure: Option<JobError> = None;
    for evaluator in evaluators {
        if !matches_filter(&evaluator.filter, &trace) {
            continue;
        }
        if !sampled(&evaluator, &trace.trace_id) {
            continue;
        }
        let assertion = match payloads::assertion(&evaluator.assertion) {
            Ok(assertion) => assertion,
            Err(error) => {
                failure = Some(error);
                break;
            }
        };
        let scored = if assertion.kind.family() == MetricFamily::Judge {
            score_with_judge(
                worker,
                &evaluator,
                &default_judge,
                &secrets,
                &trace,
                &output,
                &assertion,
            )
            .await
        } else {
            evaluate_rule(
                &assertion,
                &RuleContext {
                    output: &output,
                    case: &case,
                },
            )
            .map(|score| (score, None))
            .ok_or_else(|| JobError::broken("the assertion is not a rule"))
        };
        match scored {
            Ok((score, judge_id)) => {
                let new = scores::NewScore {
                    org_id,
                    project_id: trace.project_id,
                    run_id: None,
                    trial_id: None,
                    trace_id: Some(&trace.trace_id),
                    span_id: None,
                    metric: &score.metric,
                    value: score.value,
                    is_passed: score.is_passed,
                    source: score.source,
                    reason: score.reason.as_deref(),
                    judge_id,
                    user_id: None,
                    online_evaluator_id: Some(evaluator.id),
                };
                scores::insert_if_absent(&mut tx, &new)
                    .await
                    .map_err(JobError::from)?;
            }
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    tx.commit().await.map_err(JobError::from)?;
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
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
        cost_micro_usd: MicroUsd(trace.cost_micro_usd),
        trace_id: Some(trace.trace_id.clone()),
        ..TargetOutput::default()
    }
}

fn case_for(trace: &Trace) -> CaseSpec {
    CaseSpec {
        key: "online".to_owned(),
        description: None,
        input: CaseInput::Text(trace.input.clone().unwrap_or_default()),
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
fn matches_filter(filter: &serde_json::Value, trace: &Trace) -> bool {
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

/// sha256 of `(evaluatorId, traceId)` mapped to `0.0..1.0`; the same pair always decides the same.
fn sampled(evaluator: &OnlineEvaluator, trace_id: &str) -> bool {
    if evaluator.sample_rate >= 1.0 {
        return true;
    }
    if evaluator.sample_rate <= 0.0 {
        return false;
    }
    let mut hasher = Sha256::new();
    hasher.update(evaluator.id.as_bytes());
    hasher.update(b":");
    hasher.update(trace_id.as_bytes());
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

#[allow(clippy::too_many_arguments, reason = "one argument per judge input")]
async fn score_with_judge(
    worker: &Worker,
    evaluator: &OnlineEvaluator,
    default_judge: &Option<Judge>,
    secrets: &Resolver,
    trace: &Trace,
    output: &TargetOutput,
    assertion: &hyperion_core::Assertion,
) -> Result<(Score, Option<Uuid>), JobError> {
    let row = match evaluator.judge_id {
        Some(id) => {
            // The evaluator's own judge wins; a deleted one falls back to the default.
            let mut tx = worker
                .db
                .tenant(trace.org_id)
                .await
                .map_err(JobError::from)?;
            let found = judges::get(&mut tx, trace.org_id, id)
                .await
                .map_err(JobError::from)?;
            found.or_else(|| default_judge.clone())
        }
        None => default_judge.clone(),
    };
    let Some(judge_row) = row else {
        return Ok((
            Score {
                metric: assertion.metric_name().to_owned(),
                value: 0.0,
                is_passed: false,
                source: ScoreSource::Judge,
                reason: Some("judge_not_configured".to_owned()),
            },
            None,
        ));
    };
    let judge = crate::judges::build_with_client(
        &judge_row,
        secrets,
        worker.client.clone(),
        worker.config.egress.clone(),
        std::sync::Arc::clone(&worker.prices),
    )?;
    let verdict = judge
        .judge(&JudgeRequest {
            assertion: assertion.clone(),
            input: trace.input.clone().unwrap_or_default(),
            output: output.clone(),
            expected: None,
            context: Vec::new(),
            system_prompt: None,
        })
        .await?;
    Ok((
        Score {
            metric: assertion.metric_name().to_owned(),
            value: verdict.value.clamp(0.0, 1.0),
            is_passed: verdict.value >= assertion.effective_threshold(),
            source: ScoreSource::Judge,
            reason: Some(verdict.reason),
        },
        Some(judge_row.id),
    ))
}

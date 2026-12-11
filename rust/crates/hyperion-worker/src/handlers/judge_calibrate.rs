//! `judge_calibrate`: score every calibration item with the judge and record agreement with the
//! human labels.
use chrono::{SecondsFormat, Utc};
use hyperion_core::TargetOutput;
use hyperion_db::models::library::CalibrationItem;
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::repo::judges;
use hyperion_providers::JudgeRequest;
use serde_json::{Value, json};

use crate::error::JobError;
use crate::payloads;
use crate::worker::Worker;

use super::eval_run::secrets_for;

/// Handles one `judge_calibrate` job.
///
/// # Errors
/// `not_found` when the judge is not this tenant's; a transient error when a judge call failed; a
/// lease-lost outcome when another worker owns the job. No transaction is open across a judge call.
pub async fn handle(worker: &Worker, job: &ClaimedJob) -> Result<(), JobError> {
    let payload = payloads::judge_calibrate(&job.payload)?;
    let org_id = job.org_id;
    let (judge, items, secrets) = {
        let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
        let judge = judges::get(&mut tx, org_id, payload.judge_id)
            .await
            .map_err(JobError::from)?
            .ok_or_else(JobError::not_found)?;
        let items = judges::calibration_items(&mut tx, org_id, judge.id)
            .await
            .map_err(JobError::from)?;
        let secrets = secrets_for(worker, &mut tx, org_id, judge.project_id).await?;
        tx.commit().await.map_err(JobError::from)?;
        (judge, items, secrets)
    };
    let adapter = crate::judges::build_with_client(
        &judge,
        &secrets,
        worker.client.clone(),
        worker.config.egress.clone(),
        worker.prices().await?,
    )?;

    let mut values: Vec<(f64, String)> = Vec::with_capacity(items.len());
    for item in &items {
        values.push(score_item(&adapter, item).await?);
    }
    let pairs: Vec<(f64, f64)> = items
        .iter()
        .zip(&values)
        .map(|(item, value)| (item.human_value, value.0))
        .collect();
    let agreement = agreement(&pairs);

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    super::eval_run::check_lease(&mut tx, job, worker).await?;
    for (item, value) in items.iter().zip(&values) {
        judges::set_item_score(&mut tx, org_id, item.id, value.0, &value.1)
            .await
            .map_err(JobError::from)?;
    }
    judges::set_agreement(&mut tx, org_id, judge.id, &agreement)
        .await
        .map_err(JobError::from)?;
    tx.commit().await.map_err(JobError::from)?;
    Ok(())
}

async fn score_item(
    adapter: &std::sync::Arc<dyn hyperion_providers::Judge>,
    item: &CalibrationItem,
) -> Result<(f64, String), JobError> {
    let assertion = payloads::assertion(&item.assertion)?;
    let context: Vec<String> = item
        .context
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default();
    let verdict = adapter
        .judge(&JudgeRequest {
            assertion,
            input: item.input.clone(),
            output: TargetOutput {
                text: item.output.clone(),
                ..TargetOutput::default()
            },
            expected: item.expected.clone(),
            context,
            system_prompt: None,
            conversation: None,
        })
        .await?;
    Ok((verdict.value.clamp(0.0, 1.0), verdict.reason))
}

/// `{ n, accuracy, cohenKappa, pearson, computedAt }`. A value at or above 0.5 is the positive
/// class for kappa; Pearson is null when either side has no spread.
fn agreement(pairs: &[(f64, f64)]) -> Value {
    let n = pairs.len();
    let positive = |value: f64| value >= 0.5;
    let accuracy = if n == 0 {
        0.0
    } else {
        let agree = pairs
            .iter()
            .filter(|(human, judge)| positive(*human) == positive(*judge))
            .count();
        fraction(agree, n)
    };
    let human_positive = pairs.iter().filter(|(human, _)| positive(*human)).count();
    let judge_positive = pairs.iter().filter(|(_, judge)| positive(*judge)).count();
    let cohen_kappa = if n == 0 {
        0.0
    } else {
        let human_positive = fraction(human_positive, n);
        let judge_positive = fraction(judge_positive, n);
        let chance =
            human_positive * judge_positive + (1.0 - human_positive) * (1.0 - judge_positive);
        let expected = 1.0 - chance;
        if expected.abs() < f64::EPSILON {
            0.0
        } else {
            (accuracy - chance) / expected
        }
    };
    let pearson = correlation(pairs);
    json!({
        "n": n,
        "accuracy": accuracy,
        "cohenKappa": cohen_kappa,
        "pearson": pearson,
        "computedAt": Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true),
    })
}

fn fraction(part: usize, whole: usize) -> f64 {
    if whole == 0 {
        return 0.0;
    }
    #[allow(
        clippy::cast_precision_loss,
        reason = "an agreement ratio does not need integer precision"
    )]
    {
        part as f64 / whole as f64
    }
}

fn correlation(pairs: &[(f64, f64)]) -> Option<f64> {
    if pairs.len() < 2 {
        return None;
    }
    let count = pairs.len();
    #[allow(
        clippy::cast_precision_loss,
        reason = "a correlation does not need integer precision"
    )]
    let count_f = count as f64;
    let human_mean = pairs.iter().map(|(human, _)| human).sum::<f64>() / count_f;
    let judge_mean = pairs.iter().map(|(_, judge)| judge).sum::<f64>() / count_f;
    let mut covariance = 0.0;
    let mut human_variance = 0.0;
    let mut judge_variance = 0.0;
    for (human, judge) in pairs {
        let human_delta = human - human_mean;
        let judge_delta = judge - judge_mean;
        covariance += human_delta * judge_delta;
        human_variance += human_delta * human_delta;
        judge_variance += judge_delta * judge_delta;
    }
    let denominator = (human_variance * judge_variance).sqrt();
    if denominator.abs() < f64::EPSILON {
        return None;
    }
    Some(covariance / denominator)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::agreement;

    #[test]
    fn perfect_agreement_has_correlation_one_and_a_constant_side_is_null() {
        let value = agreement(&[(1.0, 1.0), (0.0, 0.0), (1.0, 1.0), (0.0, 0.0)]);
        assert!((value["accuracy"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        assert!((value["cohenKappa"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        assert!((value["pearson"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        let constant = agreement(&[(1.0, 1.0), (1.0, 1.0)]);
        assert!(constant["pearson"].is_null());
    }

    #[test]
    fn a_disagreement_lowers_accuracy_and_kappa() {
        let value = agreement(&[(1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.0, 0.0)]);
        assert!((value["accuracy"].as_f64().unwrap() - 0.5).abs() < 1e-9);
        assert!(value["cohenKappa"].as_f64().unwrap() < 0.1);
        assert!(value["pearson"].as_f64().unwrap().abs() < 1e-9);
    }
}

//! `judge_calibrate`: score every calibration item with the judge and record agreement with the
//! human labels.
use chrono::{SecondsFormat, Utc};
use hyperion_core::TargetOutput;
use hyperion_db::models::library::CalibrationItem;
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::repo::judges;
use hyperion_providers::JudgeRequest;
use serde_json::{Value, json};
use uuid::Uuid;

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

    // One bad item never fails the whole job: its own error is recorded and the rest still score.
    // A retryable failure (a judge call that could not reach the model) still stops the job, so
    // the loop retries it unchanged instead of writing partial scores the user would not trust.
    let mut scored: Vec<CalibrationItem> = Vec::new();
    let mut values: Vec<(f64, String)> = Vec::new();
    let mut failures: Vec<(Uuid, String)> = Vec::new();
    for item in items {
        match score_item(&adapter, &item).await {
            Ok((value, reason)) => {
                scored.push(item);
                values.push((value, reason));
            }
            Err(error) if !error.retryable => {
                let message = error
                    .detail
                    .clone()
                    .unwrap_or_else(|| error.code.to_owned());
                failures.push((item.id, message));
            }
            Err(error) => return Err(error),
        }
    }
    let pairs: Vec<(f64, f64)> = scored
        .iter()
        .zip(&values)
        .map(|(item, value)| (item.human_value, value.0))
        .collect();
    let agreement = agreement(&scored, &pairs);

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    super::eval_run::check_lease(&mut tx, job, worker).await?;
    for (item, value) in scored.iter().zip(&values) {
        judges::set_item_score(&mut tx, org_id, item.id, value.0, &value.1)
            .await
            .map_err(JobError::from)?;
    }
    for (item_id, message) in &failures {
        judges::set_item_error(&mut tx, org_id, *item_id, message)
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
    let parsed = payloads::assertion(&item.assertion)?;
    let catalogue = hyperion_core::catalogue().map_err(|error| {
        JobError::broken(format!("judge template catalogue unavailable: {}", error.0))
    })?;
    let expanded = hyperion_core::expand(catalogue, &parsed)
        .map_err(|error| JobError::broken(format!("the assertion is not valid: {error}")))?;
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
    let tool_calls = if expanded.needs.contains(&hyperion_core::Need::ToolCalls) {
        serde_json::from_value(item.tool_calls.clone()).unwrap_or_default()
    } else {
        Vec::new()
    };
    let verdict = adapter
        .judge(&JudgeRequest {
            assertion: expanded.assertion,
            input: item.input.clone(),
            output: TargetOutput {
                text: item.output.clone(),
                ..TargetOutput::default()
            },
            expected: item.expected.clone(),
            context,
            system_prompt: None,
            conversation: None,
            tool_calls,
            reason_language: item.language.clone().or(expanded.language),
        })
        .await?;
    Ok((verdict.value.clamp(0.0, 1.0), verdict.reason))
}

/// `{ n, accuracy, cohenKappa, pearson, byTemplate, computedAt }`. A value at or above 0.5 is
/// the positive class for kappa; Pearson is null when either side has no spread. `byTemplate`
/// breaks the same numbers down per installed template (`"key@version"`, each with a
/// `byLanguage` split); hand-made items count in the overall numbers only.
fn agreement(items: &[CalibrationItem], pairs: &[(f64, f64)]) -> Value {
    let mut value = agreement_stats(pairs);
    let by_template = by_template(items, pairs);
    let mut object = value.as_object().cloned().unwrap_or_default();
    object.insert("byTemplate".to_owned(), by_template);
    object.insert(
        "computedAt".to_owned(),
        Value::from(Utc::now().to_rfc3339_opts(SecondsFormat::Millis, true)),
    );
    value = Value::Object(object);
    value
}

/// `{ n, accuracy, cohenKappa, pearson }` for one set of (human, judge) pairs.
fn agreement_stats(pairs: &[(f64, f64)]) -> Value {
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
    })
}

type Pairs = Vec<(f64, f64)>;
type LanguagePairs = std::collections::BTreeMap<String, Pairs>;

/// `{ "key@version": { n, accuracy, cohenKappa, pearson, byLanguage: { "en": {…}, … } } }` over
/// the items that came from a template, in key order.
fn by_template(items: &[CalibrationItem], pairs: &[(f64, f64)]) -> Value {
    use std::collections::BTreeMap;
    let mut groups: BTreeMap<String, (Pairs, LanguagePairs)> = BTreeMap::new();
    for (item, pair) in items.iter().zip(pairs) {
        let (Some(key), Some(version)) = (&item.template_key, &item.template_version) else {
            continue;
        };
        let name = format!("{key}@{version}");
        let (group, by_language) = groups.entry(name).or_default();
        group.push(*pair);
        if let Some(language) = &item.language {
            by_language.entry(language.clone()).or_default().push(*pair);
        }
    }
    let mut out = serde_json::Map::new();
    for (name, (group, by_language)) in groups {
        let mut entry = agreement_stats(&group)
            .as_object()
            .cloned()
            .unwrap_or_default();
        let mut languages = serde_json::Map::new();
        for (language, entries) in by_language {
            languages.insert(language, agreement_stats(&entries));
        }
        entry.insert("byLanguage".to_owned(), Value::Object(languages));
        out.insert(name, Value::Object(entry));
    }
    Value::Object(out)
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
    use hyperion_db::models::library::CalibrationItem;
    use serde_json::{Value, json};
    use uuid::Uuid;

    fn item(key: Option<&str>, language: Option<&str>) -> CalibrationItem {
        CalibrationItem {
            id: Uuid::now_v7(),
            org_id: Uuid::now_v7(),
            judge_id: Uuid::now_v7(),
            assertion: json!({}),
            input: String::new(),
            output: String::new(),
            context: json!([]),
            expected: None,
            human_value: 1.0,
            judge_value: None,
            judge_reason: None,
            template_key: key.map(str::to_owned),
            template_version: key.map(|_| 1),
            language: language.map(str::to_owned),
            ordinal: key.map(|_| 0),
            tool_calls: Value::Array(Vec::new()),
            created_at: chrono::Utc::now(),
            updated_at: chrono::Utc::now(),
        }
    }

    #[test]
    fn perfect_agreement_has_correlation_one_and_a_constant_side_is_null() {
        let value = agreement(&[], &[(1.0, 1.0), (0.0, 0.0), (1.0, 1.0), (0.0, 0.0)]);
        assert!((value["accuracy"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        assert!((value["cohenKappa"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        assert!((value["pearson"].as_f64().unwrap() - 1.0).abs() < 1e-9);
        let constant = agreement(&[], &[(1.0, 1.0), (1.0, 1.0)]);
        assert!(constant["pearson"].is_null());
    }

    #[test]
    fn a_disagreement_lowers_accuracy_and_kappa() {
        let value = agreement(&[], &[(1.0, 0.0), (0.0, 1.0), (1.0, 1.0), (0.0, 0.0)]);
        assert!((value["accuracy"].as_f64().unwrap() - 0.5).abs() < 1e-9);
        assert!(value["cohenKappa"].as_f64().unwrap() < 0.1);
        assert!(value["pearson"].as_f64().unwrap().abs() < 1e-9);
    }

    #[test]
    fn by_template_splits_agreement_and_skips_hand_items() {
        let items = vec![
            item(Some("helpfulness"), Some("en")),
            item(Some("helpfulness"), Some("en")),
            item(Some("helpfulness"), Some("id")),
            item(Some("helpfulness"), Some("id")),
            item(None, None),
        ];
        let pairs = [(1.0, 1.0), (0.0, 0.0), (1.0, 1.0), (0.0, 0.0), (1.0, 0.0)];
        let value = agreement(&items, &pairs);
        let entry = &value["byTemplate"]["helpfulness@1"];
        assert_eq!(entry["n"], 4);
        assert_eq!(entry["byLanguage"]["en"]["n"], 2);
        assert_eq!(entry["byLanguage"]["id"]["n"], 2);
        // The hand-made item counts in the overall numbers only.
        assert_eq!(value["n"], 5);
    }
}

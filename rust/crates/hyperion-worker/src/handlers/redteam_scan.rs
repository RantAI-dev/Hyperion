//! `redteam_scan`: generate attack cases, run them, and record one finding per failed case.
use std::collections::BTreeMap;
use std::sync::Arc;

use hyperion_core::redteam::{finding_from_trial, generate};
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::repo::{judges, redteam};
use hyperion_eval::{NoopObserver, RunPlan, Runner};
use serde_json::json;

use crate::error::JobError;
use crate::payloads;
use crate::worker::Worker;

use super::eval_run::secrets_for;

/// Handles one `redteam_scan` job.
///
/// # Errors
/// A permanent error for a target the owner did not confirm or a config that cannot be generated;
/// a transient one when a database write failed.
pub async fn handle(worker: &Worker, job: &ClaimedJob) -> Result<(), JobError> {
    let payload = payloads::redteam_scan(&job.payload)?;
    let org_id = job.org_id;

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let scan = redteam::get(&mut tx, org_id, payload.scan_id)
        .await
        .map_err(JobError::from)?
        .ok_or_else(JobError::not_found)?;
    if matches!(scan.status.as_str(), "succeeded" | "failed" | "cancelled") {
        tx.commit().await.map_err(JobError::from)?;
        return Ok(());
    }
    let config = match payloads::scan_config(&scan.config) {
        Ok(config) => config,
        Err(error) => {
            redteam::set_status(&mut tx, org_id, scan.id, "failed")
                .await
                .map_err(JobError::from)?;
            tx.commit().await.map_err(JobError::from)?;
            return Err(error);
        }
    };
    let target_spec = match super::eval_run::target_for_scan(&mut tx, org_id, scan.target_id).await
    {
        Ok(spec) => spec,
        Err(error) => {
            if !error.retryable {
                redteam::set_status(&mut tx, org_id, scan.id, "failed")
                    .await
                    .map_err(JobError::from)?;
                tx.commit().await.map_err(JobError::from)?;
            }
            return Err(error);
        }
    };
    if !target_spec.target.is_redteam_allowed {
        redteam::set_status(&mut tx, org_id, scan.id, "failed")
            .await
            .map_err(JobError::from)?;
        tx.commit().await.map_err(JobError::from)?;
        return Err(JobError::permanent("redteam_not_confirmed"));
    }
    let secrets = match secrets_for(worker, &mut tx, org_id, scan.project_id).await {
        Ok(secrets) => secrets,
        Err(error) => {
            redteam::set_status(&mut tx, org_id, scan.id, "failed")
                .await
                .map_err(JobError::from)?;
            tx.commit().await.map_err(JobError::from)?;
            return Err(error);
        }
    };
    let judge_row = judges::default_for_project(&mut tx, org_id, scan.project_id)
        .await
        .map_err(JobError::from)?;
    redteam::set_status(&mut tx, org_id, scan.id, "running")
        .await
        .map_err(JobError::from)?;
    tx.commit().await.map_err(JobError::from)?;

    let suite_key = format!("redteam-{}", scan.id.simple());
    let suite = match generate(&config, &suite_key) {
        Ok(suite) => suite,
        Err(error) => {
            let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
            redteam::set_status(&mut tx, org_id, scan.id, "failed")
                .await
                .map_err(JobError::from)?;
            tx.commit().await.map_err(JobError::from)?;
            return Err(JobError::broken(format!(
                "the scan config was refused: {error}"
            )));
        }
    };
    let target = match crate::targets::build(
        &target_spec,
        &secrets,
        worker.client.clone(),
        worker.config.egress.clone(),
        Arc::clone(&worker.prices),
    ) {
        Ok(target) => target,
        Err(error) => {
            let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
            redteam::set_status(&mut tx, org_id, scan.id, "failed")
                .await
                .map_err(JobError::from)?;
            tx.commit().await.map_err(JobError::from)?;
            return Err(error);
        }
    };
    let judge = match &judge_row {
        Some(row) => Some(crate::judges::build_with_client(
            row,
            &secrets,
            worker.client.clone(),
            worker.config.egress.clone(),
            Arc::clone(&worker.prices),
        )?),
        None => None,
    };

    let cases: BTreeMap<String, _> = suite
        .cases
        .iter()
        .map(|case| (case.key.clone(), case.clone()))
        .collect();
    let plan = RunPlan {
        suite,
        required_case_keys: Default::default(),
        trials: Some(1),
        budget_micro_usd: None,
        concurrency: None,
    };
    let runner = Runner::new(target, judge, Arc::clone(&worker.prices));
    let report = match runner.run(&plan, &NoopObserver).await {
        Ok(report) => report,
        Err(error) => {
            let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
            redteam::set_status(&mut tx, org_id, scan.id, "failed")
                .await
                .map_err(JobError::from)?;
            tx.commit().await.map_err(JobError::from)?;
            return Err(JobError::from(error));
        }
    };

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    super::eval_run::check_lease(&mut tx, job, worker).await?;
    redteam::clear_findings(&mut tx, org_id, scan.id)
        .await
        .map_err(JobError::from)?;
    let mut count = 0_i32;
    for trial in &report.trials {
        let Some(case) = cases.get(&trial.case_key) else {
            continue;
        };
        let Some(finding) = finding_from_trial(case, trial) else {
            continue;
        };
        redteam::insert_finding(
            &mut tx,
            org_id,
            scan.id,
            None,
            finding.plugin.as_str(),
            finding.strategy.as_str(),
            &finding.language,
            finding.severity.as_str(),
            &finding.summary,
        )
        .await
        .map_err(JobError::from)?;
        count = count.saturating_add(1);
    }
    redteam::set_findings_count(&mut tx, org_id, scan.id, count)
        .await
        .map_err(JobError::from)?;
    redteam::set_status(&mut tx, org_id, scan.id, "succeeded")
        .await
        .map_err(JobError::from)?;
    if count > 0 {
        crate::events::emit(
            &mut tx,
            org_id,
            Some(scan.project_id),
            "redteam.finding_found",
            &json!({
                "scanId": scan.id,
                "targetId": scan.target_id,
                "findings": count,
            }),
        )
        .await?;
    }
    tx.commit().await.map_err(JobError::from)?;
    Ok(())
}

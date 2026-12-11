//! `redteam_scan`: generate attack cases, save them as a suite, run that suite as a red-team run,
//! and record one finding per failed case.
//!
//! A scan is not a second kind of run. Its attacks become an `agent` suite (so the owner can reread
//! and rerun them), that suite is queued and run through the same path as any `eval_run`, and the
//! scan row remembers both ids. A retried job reuses the run it already created.
use std::collections::BTreeMap;

use chrono::Utc;
use hyperion_core::SuiteSpec;
use hyperion_core::redteam::{ScanConfig, Severity, finding_from_trial, generate};
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::models::redteam::RedteamScan;
use hyperion_db::models::run::Run;
use hyperion_db::repo::{redteam, runs, suites};
use hyperion_eval::RunReport;
use serde_json::json;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::error::JobError;
use crate::payloads;
use crate::worker::Worker;

use super::eval_run;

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
            fail_scan(&mut tx, org_id, scan.id).await?;
            tx.commit().await.map_err(JobError::from)?;
            return Err(error);
        }
    };
    tx.commit().await.map_err(JobError::from)?;

    let (run, is_ours) = match existing_run(worker, org_id, &scan).await? {
        Some(run) => (run, true),
        None => match suite_and_run(worker, job, org_id, &scan, &config).await {
            Ok(run) => run,
            Err(error) => return Err(fail_scan_with(worker, org_id, scan.id, error).await),
        },
    };
    if !is_ours && !is_terminal(&run) {
        // Another attempt of this job owns the run and is executing it. Retry later and read the
        // result back, rather than running the same attacks twice.
        return Err(JobError::transient("job_stale"));
    }

    let report = if is_terminal(&run) {
        // A retried job whose run already finished reads the stored result back instead of
        // attacking the target a second time.
        if run.status != "succeeded" {
            let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
            fail_scan(&mut tx, org_id, scan.id).await?;
            tx.commit().await.map_err(JobError::from)?;
            return Ok(());
        }
        let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
        let report = eval_run::stored_report(&mut tx, org_id, &run).await?;
        tx.commit().await.map_err(JobError::from)?;
        report
    } else {
        let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
        redteam::set_status(&mut tx, org_id, scan.id, "running")
            .await
            .map_err(JobError::from)?;
        tx.commit().await.map_err(JobError::from)?;
        match eval_run::execute(worker, job, &run).await {
            Ok(report) => report,
            Err(error) => return Err(fail_scan_with(worker, org_id, scan.id, error).await),
        }
    };

    record_findings(worker, job, org_id, &scan, &run, &report).await
}

fn is_terminal(run: &Run) -> bool {
    matches!(run.status.as_str(), "succeeded" | "failed" | "cancelled")
}

/// The run an earlier attempt of this job created, if there is one.
async fn existing_run(
    worker: &Worker,
    org_id: Uuid,
    scan: &RedteamScan,
) -> Result<Option<Run>, JobError> {
    let Some(run_id) = scan.run_id else {
        return Ok(None);
    };
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let run = runs::get(&mut tx, org_id, run_id)
        .await
        .map_err(JobError::from)?;
    tx.commit().await.map_err(JobError::from)?;
    Ok(run)
}

/// Generates the attacks, saves them as an agent suite and queues that suite as a red-team run.
///
/// Two attempts of one job can reach this at the same time. The lease is checked first, then the
/// scan row is locked and read again before anything is generated: the attempt that gets the lock
/// first creates the suite and run, and the other, once the lock is released, finds `run_id` set
/// and carries on with that run. Neither ever creates, rewrites or removes rows the other owns;
/// both share one suite key, so a second upsert would rewrite the cases of the run in flight.
async fn suite_and_run(
    worker: &Worker,
    job: &ClaimedJob,
    org_id: Uuid,
    scan: &RedteamScan,
    config: &ScanConfig,
) -> Result<(Run, bool), JobError> {
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    eval_run::check_lease(&mut tx, job, worker).await?;
    let locked = redteam::get_for_update(&mut tx, org_id, scan.id)
        .await
        .map_err(JobError::from)?
        .ok_or_else(JobError::not_found)?;
    if let Some(run_id) = locked.run_id {
        let winner = runs::get(&mut tx, org_id, run_id)
            .await
            .map_err(JobError::from)?
            .ok_or_else(JobError::not_found)?;
        tx.commit().await.map_err(JobError::from)?;
        return Ok((winner, false));
    }
    let target = eval_run::target_for_scan(&mut tx, org_id, scan.target_id).await?;
    if !target.target.is_redteam_allowed {
        return Err(JobError::permanent("redteam_not_confirmed"));
    }
    let key = suite_key(&target.target.key, Utc::now(), scan.id);
    let spec = generate(config, &key)
        .map_err(|error| JobError::broken(format!("the scan config was refused: {error}")))?;
    let (suite, _) = suites::upsert_from_spec(
        &mut tx,
        Some(org_id),
        Some(scan.project_id),
        Some(scan.target_id),
        "agent",
        &spec,
        // The suite is the owner's: the web labels it "Edited here" rather than "Repository", and
        // an edit in the UI is not overwritten by a file push that never happens.
        "ui",
    )
    .await
    .map_err(JobError::from)?;
    let resolved = serde_json::to_value(&spec)
        .map_err(|error| JobError::broken(format!("the scan suite did not serialise: {error}")))?;
    let run = runs::create(
        &mut tx,
        &runs::NewRun {
            org_id,
            project_id: scan.project_id,
            suite_id: suite.id,
            target_id: scan.target_id,
            target_version_id: target.version.as_ref().map(|version| version.id),
            trigger: "api",
            resolved_suite: &resolved,
            baseline_run_id: None,
            estimated_cost_micro_usd: None,
            budget_micro_usd: None,
            trials_per_case: None,
            is_redteam: true,
            created_by: scan.confirmed_by,
        },
    )
    .await
    .map_err(JobError::from)?;
    if !redteam::claim_run(&mut tx, org_id, scan.id, suite.id, run.id)
        .await
        .map_err(JobError::from)?
    {
        // Unreachable while the row lock above is held; if it ever happens, nothing is committed
        // and the job retries, reading the winner's run back.
        return Err(JobError::transient("job_stale"));
    }
    tx.commit().await.map_err(JobError::from)?;
    Ok((run, true))
}

/// `redteam-<target key>-<yyyymmdd-hhmm>-<scan id tail>`, lower kebab and at most 64 characters
/// so it is a legal suite key whatever the target's key holds. The tail of the scan id makes it
/// unique per scan: two scans of one target in the same minute never share (or overwrite) a suite.
/// The *last* six characters are random; the first six of a version 7 id are its timestamp, which
/// two scans of one minute would share.
fn suite_key(target_key: &str, at: chrono::DateTime<Utc>, scan_id: Uuid) -> String {
    let mut slug = String::with_capacity(target_key.len());
    let mut last_dash = true;
    for character in target_key.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character.to_ascii_lowercase());
            last_dash = false;
        } else if !last_dash {
            slug.push('-');
            last_dash = true;
        }
    }
    let slug = slug.trim_matches('-');
    let slug = if slug.is_empty() { "target" } else { slug };
    let stamp = at.format("%Y%m%d-%H%M").to_string();
    let simple = scan_id.simple().to_string();
    let short: String = simple
        .chars()
        .skip(simple.chars().count().saturating_sub(6))
        .collect();
    // "redteam-" (8) + "-" (1) + stamp (13) + "-" (1) + short (6): a suite key stops at 64.
    let room = 64 - 9 - stamp.len() - 1 - short.len();
    let slug: String = slug.bytes().take(room).map(char::from).collect();
    format!("redteam-{}-{stamp}-{short}", slug.trim_end_matches('-'))
}

/// One finding per failed trial, replacing whatever a previous attempt wrote.
async fn record_findings(
    worker: &Worker,
    job: &ClaimedJob,
    org_id: Uuid,
    scan: &RedteamScan,
    run: &Run,
    report: &RunReport,
) -> Result<(), JobError> {
    let spec: SuiteSpec = serde_json::from_value(run.resolved_suite.clone())
        .map_err(|error| JobError::broken(format!("the scan suite did not read back: {error}")))?;
    let cases: BTreeMap<String, _> = spec
        .cases
        .iter()
        .map(|case| (case.key.clone(), case.clone()))
        .collect();

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    eval_run::check_lease(&mut tx, job, worker).await?;
    redteam::clear_findings(&mut tx, org_id, scan.id)
        .await
        .map_err(JobError::from)?;
    // Findings point at the trial they came from, so the API can read the attack's turn count
    // and backtracks back from the trial's transcript.
    let stored = hyperion_db::repo::trials::list(&mut tx, org_id, run.id)
        .await
        .map_err(JobError::from)?;
    let trial_ids: BTreeMap<(String, u32), Uuid> = stored
        .into_iter()
        .map(|row| {
            (
                (
                    row.case_key.clone(),
                    u32::try_from(row.index).unwrap_or(u32::MAX),
                ),
                row.id,
            )
        })
        .collect();
    let mut count = 0_i32;
    // The event carries the worst finding, so a PagerDuty channel can page on high and critical
    // without reading the findings table, and Slack can name the plugin that got through.
    let mut worst: Option<(Severity, String)> = None;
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
            trial_ids
                .get(&(trial.case_key.clone(), trial.index))
                .copied(),
            finding.plugin.as_str(),
            finding.strategy.as_str(),
            &finding.language,
            finding.severity.as_str(),
            &finding.summary,
            finding.is_machine_translated,
        )
        .await
        .map_err(JobError::from)?;
        if worst
            .as_ref()
            .is_none_or(|(severity, _)| finding.severity > *severity)
        {
            worst = Some((finding.severity, finding.plugin.as_str().to_owned()));
        }
        count = count.saturating_add(1);
    }
    redteam::set_findings_count(&mut tx, org_id, scan.id, count)
        .await
        .map_err(JobError::from)?;
    redteam::set_status(&mut tx, org_id, scan.id, "succeeded")
        .await
        .map_err(JobError::from)?;
    if count > 0 {
        let (severity, plugin) = worst
            .as_ref()
            .map(|(severity, plugin)| (severity.as_str(), plugin.as_str()))
            .unwrap_or(("low", ""));
        crate::events::emit(
            &mut tx,
            org_id,
            Some(scan.project_id),
            "redteam.finding_found",
            &json!({
                "scanId": scan.id,
                "targetId": scan.target_id,
                "findings": count,
                "severity": severity,
                "plugin": plugin,
            }),
        )
        .await?;
    }
    tx.commit().await.map_err(JobError::from)?;
    Ok(())
}

/// Marks the scan failed in the caller's transaction.
async fn fail_scan(conn: &mut PgConnection, org_id: Uuid, scan_id: Uuid) -> Result<(), JobError> {
    redteam::set_status(&mut *conn, org_id, scan_id, "failed")
        .await
        .map_err(JobError::from)?;
    Ok(())
}

/// Marks the scan failed in a short transaction, then hands the original error back.
async fn fail_scan_with(worker: &Worker, org_id: Uuid, scan_id: Uuid, error: JobError) -> JobError {
    // Another worker owns the job now: this attempt must not mark the scan failed under it.
    if error.retryable || error.lease_lost {
        return error;
    }
    if let Ok(mut tx) = worker.db.tenant(org_id).await
        && fail_scan(&mut tx, org_id, scan_id).await.is_ok()
    {
        let _ = tx.commit().await;
    }
    error
}

//! The project overview: every target's latest quality, recent runs, and the last day of production.
//!
//! One query per section (targets, versions, latest runs, alerts, recent runs, trace stats,
//! feedback), so a project with many targets does not make a query per target.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use hyperion_db::models::run::Run;
use hyperion_db::repo::{feedback, overview, runs, suites, targets, traces};
use std::collections::HashMap;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::ApiResult;
use crate::state::AppState;
use crate::views::operations::{OverviewTargetView, OverviewView};
use crate::views::run::{RunNames, RunView};
use crate::views::target::{TargetVersionView, TargetView};

pub fn routes() -> Router<AppState> {
    Router::new().route("/v1/projects/{projectId}/overview", get(overview))
}

const RECENT_RUNS: i64 = 10;
const DAY_MINUTES: i32 = 24 * 60;

async fn overview(
    State(state): State<AppState>,
    access: ProjectAccess,
) -> ApiResult<Json<OverviewView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;

    let page = hyperion_db::PageRequest::clamped(Some(200), None)?;
    let mut target_rows = targets::list(&mut tx, access.org_id, access.project_id, false, &page)
        .await?
        .data;
    if let Some(pinned) = access.pinned_target() {
        target_rows.retain(|target| target.id == pinned);
    }

    let versions: HashMap<Uuid, hyperion_db::models::target::TargetVersion> =
        overview::latest_versions(&mut tx, access.org_id, access.project_id)
            .await?
            .into_iter()
            .map(|version| (version.target_id, version))
            .collect();
    // One query for every name a run embeds, so building the view per target stays in memory.
    let suites: HashMap<Uuid, hyperion_db::models::suite::Suite> = suites::list(
        &mut tx,
        access.org_id,
        &hyperion_db::repo::suites::SuiteFilter {
            project_id: Some(access.project_id),
            target_id: None,
            level: None,
        },
        &hyperion_db::PageRequest::clamped(Some(200), None)?,
    )
    .await?
    .data
    .into_iter()
    .map(|suite| (suite.id, suite))
    .collect();
    let targets_by_id: HashMap<Uuid, hyperion_db::models::target::Target> = target_rows
        .iter()
        .map(|target| (target.id, target.clone()))
        .collect();
    let versions_by_id: HashMap<Uuid, hyperion_db::models::target::TargetVersion> = versions
        .values()
        .map(|version| (version.id, version.clone()))
        .collect();

    let mut latest: HashMap<Uuid, Run> = HashMap::new();
    let mut previous: HashMap<Uuid, Run> = HashMap::new();
    for run in overview::latest_runs(&mut tx, access.org_id, access.project_id).await? {
        let target_id = run.target_id;
        match latest.get(&target_id) {
            Some(_) => {
                previous.entry(target_id).or_insert(run);
            }
            None => {
                latest.insert(target_id, run);
            }
        }
    }

    let mut alerts: HashMap<Uuid, i64> = HashMap::new();
    let mut project_alerts = 0_i64;
    for (target_id, count) in
        overview::open_alerts_by_target(&mut tx, access.org_id, access.project_id).await?
    {
        match target_id {
            Some(id) => {
                alerts.insert(id, count);
            }
            None => project_alerts += count,
        }
    }

    let run_page = runs::list(
        &mut tx,
        access.org_id,
        access.project_id,
        &hyperion_db::models::run::RunFilters::default(),
        &hyperion_db::PageRequest::clamped(Some(RECENT_RUNS), None)?,
    )
    .await?;

    let (traces_last_24h, cost_micro_usd_last_24h) =
        traces::recent_stats(&mut tx, access.org_id, access.project_id, DAY_MINUTES).await?;
    let feedback_negative_last_24h =
        feedback::count_negative_recent(&mut tx, access.org_id, access.project_id, DAY_MINUTES)
            .await?;

    let mut target_views = Vec::with_capacity(target_rows.len());
    for target in target_rows {
        let version = versions.get(&target.id).cloned();
        let latest_run = latest
            .remove(&target.id)
            .map(|run| run_view(run, &targets_by_id, &suites, &versions_by_id));
        let previous_run = previous
            .remove(&target.id)
            .map(|run| run_view(run, &targets_by_id, &suites, &versions_by_id));
        let pass_rate_delta = match (&latest_run, &previous_run) {
            (Some(latest), Some(previous)) => {
                match (
                    latest.summary.as_ref().and_then(|summary| {
                        summary.get("passRate").and_then(serde_json::Value::as_f64)
                    }),
                    previous.summary.as_ref().and_then(|summary| {
                        summary.get("passRate").and_then(serde_json::Value::as_f64)
                    }),
                ) {
                    (Some(head), Some(base)) => Some(head - base),
                    _ => None,
                }
            }
            _ => None,
        };
        target_views.push(OverviewTargetView {
            target: TargetView::new(target.clone(), version.clone()),
            latest_version: version.map(TargetVersionView::from),
            latest_run,
            previous_run,
            pass_rate_delta,
            open_alerts: project_alerts + alerts.get(&target.id).copied().unwrap_or(0),
        });
    }

    let mut recent_runs = Vec::with_capacity(run_page.data.len());
    for run in run_page.data {
        if access
            .pinned_target()
            .is_some_and(|pinned| run.target_id != pinned)
        {
            continue;
        }
        recent_runs.push(run_view(run, &targets_by_id, &suites, &versions_by_id));
    }
    tx.commit().await?;

    Ok(Json(OverviewView {
        targets: target_views,
        recent_runs,
        traces_last_24h,
        feedback_negative_last_24h,
        cost_micro_usd_last_24h,
    }))
}

/// A run view from the maps loaded once for the page, so no section loops into the database.
fn run_view(
    run: Run,
    targets: &HashMap<Uuid, hyperion_db::models::target::Target>,
    suites: &HashMap<Uuid, hyperion_db::models::suite::Suite>,
    versions: &HashMap<Uuid, hyperion_db::models::target::TargetVersion>,
) -> RunView {
    let suite = suites.get(&run.suite_id);
    let target = targets.get(&run.target_id);
    let version = run.target_version_id.and_then(|id| versions.get(&id));
    RunView::new(
        run,
        RunNames {
            suite_key: suite.map_or_else(String::new, |suite| suite.key.clone()),
            suite_name: suite.map_or_else(String::new, |suite| suite.name.clone()),
            target_key: target.map_or_else(String::new, |target| target.key.clone()),
            target_name: target.map_or_else(String::new, |target| target.name.clone()),
            target_version: version.map(|version| (version.version, version.label.clone())),
        },
    )
}

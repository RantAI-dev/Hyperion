//! The project overview: every target's latest quality, recent runs, and the last day of production.
//!
//! Every section is one query, and run names come from one join over the whole page, so the query
//! count does not grow with the number of targets or runs.

use axum::extract::State;
use axum::routing::get;
use axum::{Json, Router};
use hyperion_db::models::run::Run;
use hyperion_db::repo::{feedback, overview, runs, traces};
use std::collections::HashMap;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::ApiResult;
use crate::resources::runs::views_for;
use crate::state::AppState;
use crate::views::operations::{OverviewTargetView, OverviewView};
use crate::views::run::RunView;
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

    // The overview must show every live target, not the first page of them: no page cap here.
    let mut target_rows = overview::targets(&mut tx, access.org_id, access.project_id).await?;
    if let Some(pinned) = access.pinned_target() {
        target_rows.retain(|target| target.id == pinned);
    }

    let versions: HashMap<Uuid, hyperion_db::models::target::TargetVersion> =
        overview::latest_versions(&mut tx, access.org_id, access.project_id)
            .await?
            .into_iter()
            .map(|version| (version.target_id, version))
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

    let (traces_last_24h, cost_micro_usd_last_24h, is_cost_partial_last_24h) =
        traces::recent_stats(&mut tx, access.org_id, access.project_id, DAY_MINUTES).await?;
    let feedback_negative_last_24h =
        feedback::count_negative_recent(&mut tx, access.org_id, access.project_id, DAY_MINUTES)
            .await?;

    // Every run this page renders, named by one joined read.
    let mut all_runs: Vec<Run> = latest
        .values()
        .chain(previous.values())
        .chain(run_page.data.iter())
        .cloned()
        .collect();
    all_runs.sort_by_key(|run| run.id);
    all_runs.dedup_by_key(|run| run.id);
    let views: HashMap<Uuid, RunView> =
        views_for(&mut tx, access.org_id, access.project_id, all_runs)
            .await?
            .into_iter()
            .map(|view| (view.id, view))
            .collect();

    let mut target_views = Vec::with_capacity(target_rows.len());
    for target in target_rows {
        let id = target.id;
        let version = versions.get(&id).cloned();
        let latest_run = latest.get(&id).and_then(|run| views.get(&run.id).cloned());
        let previous_run = previous
            .get(&id)
            .and_then(|run| views.get(&run.id).cloned());
        let pass_rate_delta = match (&latest_run, &previous_run) {
            (Some(latest), Some(previous)) => match (
                latest
                    .summary
                    .as_ref()
                    .and_then(|summary| summary.get("passRate"))
                    .and_then(serde_json::Value::as_f64),
                previous
                    .summary
                    .as_ref()
                    .and_then(|summary| summary.get("passRate"))
                    .and_then(serde_json::Value::as_f64),
            ) {
                (Some(head), Some(base)) => Some(head - base),
                _ => None,
            },
            _ => None,
        };
        target_views.push(OverviewTargetView {
            target: TargetView::new(target, version.clone()),
            latest_version: version.map(TargetVersionView::from),
            latest_run,
            previous_run,
            pass_rate_delta,
            open_alerts: project_alerts + alerts.get(&id).copied().unwrap_or(0),
        });
    }

    let recent_runs = run_page
        .data
        .iter()
        .filter(|run| {
            access
                .pinned_target()
                .is_none_or(|pinned| run.target_id == pinned)
        })
        .filter_map(|run| views.get(&run.id).cloned())
        .collect();
    tx.commit().await?;

    Ok(Json(OverviewView {
        targets: target_views,
        recent_runs,
        traces_last_24h,
        feedback_negative_last_24h,
        cost_micro_usd_last_24h,
        is_cost_partial_last_24h,
    }))
}

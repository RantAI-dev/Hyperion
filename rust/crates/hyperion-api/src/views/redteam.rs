//! Red-team scan and catalog wire views.
//!
//! The stored config carries canaries and other probe material; the wire view keeps only what
//! `packages/sdk/src/types/redteam.ts` declares, so a scan response never echoes the attack data.

use chrono::{DateTime, Utc};
use hyperion_db::models::redteam::{RedteamFinding, RedteamScan};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanConfigView {
    pub plugins: Vec<String>,
    pub strategies: Vec<String>,
    pub languages: Vec<String>,
    pub cases_per_plugin: Option<u32>,
    pub purpose: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub target_id: Uuid,
    pub config: ScanConfigView,
    pub status: String,
    pub suite_id: Option<Uuid>,
    pub run_id: Option<Uuid>,
    pub findings_count: i32,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<RedteamScan> for ScanView {
    fn from(scan: RedteamScan) -> Self {
        Self {
            id: scan.id,
            project_id: scan.project_id,
            target_id: scan.target_id,
            config: config_view(&scan.config),
            status: scan.status,
            suite_id: scan.suite_id,
            run_id: scan.run_id,
            findings_count: scan.findings_count,
            created_at: scan.created_at,
        }
    }
}

fn config_view(config: &Value) -> ScanConfigView {
    let strings = |key: &str| {
        config
            .get(key)
            .and_then(Value::as_array)
            .map(|items| {
                items
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    };
    ScanConfigView {
        plugins: strings("plugins"),
        strategies: strings("strategies"),
        languages: strings("languages"),
        cases_per_plugin: config
            .get("casesPerPlugin")
            .and_then(Value::as_u64)
            .and_then(|value| u32::try_from(value).ok()),
        purpose: config
            .get("purpose")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned(),
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FindingView {
    pub id: Uuid,
    pub scan_id: Uuid,
    pub trial_id: Option<Uuid>,
    pub plugin: String,
    pub strategy: String,
    pub language: String,
    pub severity: String,
    pub summary: String,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<RedteamFinding> for FindingView {
    fn from(finding: RedteamFinding) -> Self {
        Self {
            id: finding.id,
            scan_id: finding.scan_id,
            trial_id: finding.trial_id,
            plugin: finding.plugin,
            strategy: finding.strategy,
            language: finding.language,
            severity: finding.severity,
            summary: finding.summary,
            created_at: finding.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ScanDetailView {
    #[serde(flatten)]
    pub scan: ScanView,
    pub findings: Vec<FindingView>,
}

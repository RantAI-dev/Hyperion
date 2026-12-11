//! Typed views of the job payloads the API writes. The shapes are fixed by that writer.
use chrono::{DateTime, Utc};
use hyperion_core::redteam::ScanConfig;
use hyperion_core::{Assertion, CaseSpec, SuiteSpec, TargetOutput};
use serde::Deserialize;
use serde_json::Value;
use uuid::Uuid;

use crate::error::JobError;

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EvalRun {
    pub run_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct RedteamScan {
    pub scan_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct OnlineEval {
    /// The `traces.id` row id, not the W3C trace id.
    #[serde(default)]
    pub trace_row_id: Option<Uuid>,
    /// A conversation to score as a whole; set instead of `traceRowId`.
    #[serde(default)]
    pub session_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookDelivery {
    pub webhook_id: Uuid,
    pub event_id: Uuid,
    pub event_type: String,
    /// When the event happened, fixed by [`crate::events::emit`]. A job queued before the field
    /// existed has none, and the delivery stamps the body with the delivery time instead.
    #[serde(default)]
    pub occurred_at: Option<String>,
    pub data: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertDelivery {
    pub channel_id: Uuid,
    pub event_id: Uuid,
    pub event_type: String,
    /// When the event happened, fixed by [`crate::events::emit`].
    #[serde(default)]
    pub occurred_at: Option<String>,
    pub data: Value,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JudgeCalibrate {
    pub judge_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceExport {
    pub destination_id: Uuid,
    pub window_start: DateTime<Utc>,
    pub window_end: DateTime<Utc>,
}

fn parse<T: for<'de> Deserialize<'de>>(payload: &Value, what: &str) -> Result<T, JobError> {
    serde_json::from_value(payload.clone())
        .map_err(|error| JobError::broken(format!("the {what} payload is not valid: {error}")))
}

pub fn eval_run(payload: &Value) -> Result<EvalRun, JobError> {
    parse(payload, "eval_run")
}

pub fn redteam_scan(payload: &Value) -> Result<RedteamScan, JobError> {
    parse(payload, "redteam_scan")
}

pub fn online_eval(payload: &Value) -> Result<OnlineEval, JobError> {
    parse(payload, "online_eval")
}

pub fn webhook_delivery(payload: &Value) -> Result<WebhookDelivery, JobError> {
    parse(payload, "webhook")
}

pub fn alert_delivery(payload: &Value) -> Result<AlertDelivery, JobError> {
    parse(payload, "alert_delivery")
}

pub fn judge_calibrate(payload: &Value) -> Result<JudgeCalibrate, JobError> {
    parse(payload, "judge_calibrate")
}

pub fn trace_export(payload: &Value) -> Result<TraceExport, JobError> {
    parse(payload, "trace_export")
}

/// Parses the suite a run was queued with.
///
/// # Errors
/// A permanent error when the stored JSON is not a suite.
pub fn suite(value: &Value) -> Result<SuiteSpec, JobError> {
    serde_json::from_value(value.clone())
        .map_err(|error| JobError::broken(format!("the run's suite is not valid: {error}")))
}

/// Parses the resolved suite text for one case.
///
/// # Errors
/// A permanent error when a case is not valid.
pub fn case(value: &Value) -> Result<CaseSpec, JobError> {
    serde_json::from_value(value.clone())
        .map_err(|error| JobError::broken(format!("the case is not valid: {error}")))
}

/// Parses an assertion stored on an online evaluator.
///
/// # Errors
/// A permanent error when the assertion is not valid.
pub fn assertion(value: &Value) -> Result<Assertion, JobError> {
    serde_json::from_value(value.clone())
        .map_err(|error| JobError::broken(format!("the assertion is not valid: {error}")))
}

/// Parses a red-team scan config.
///
/// # Errors
/// A permanent error when the stored config is not valid.
pub fn scan_config(value: &Value) -> Result<ScanConfig, JobError> {
    serde_json::from_value(value.clone())
        .map_err(|error| JobError::broken(format!("the scan config is not valid: {error}")))
}

/// Parses a target output stored in a trial.
///
/// # Errors
/// A permanent error when the stored JSON is not an output.
pub fn output(value: &Value) -> Result<TargetOutput, JobError> {
    serde_json::from_value(value.clone())
        .map_err(|error| JobError::broken(format!("the stored output is not valid: {error}")))
}

//! Wire views for scheduled trace export, as `packages/sdk/src/types/operations.ts`. The credential
//! ciphertexts are never part of a view.
use chrono::{DateTime, Utc};
use hyperion_db::models::export::TraceExportDestination;
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceExportDestinationView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    /// The access key id's last four characters, as `"…WXYZ"`; never the full key.
    pub credential_hint: String,
    pub path_style: bool,
    pub schedule: String,
    pub is_enabled: bool,
    /// Start of the next window the worker will export.
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub watermark: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub last_exported_at: Option<DateTime<Utc>>,
    /// A short fixed sentence set when the queue gave up; `null` after a success.
    pub last_error: Option<String>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl From<TraceExportDestination> for TraceExportDestinationView {
    fn from(destination: TraceExportDestination) -> Self {
        Self {
            id: destination.id,
            project_id: destination.project_id,
            endpoint: destination.endpoint,
            region: destination.region,
            bucket: destination.bucket,
            prefix: destination.prefix,
            credential_hint: destination.credential_hint,
            path_style: destination.path_style,
            schedule: destination.schedule,
            is_enabled: destination.is_enabled,
            watermark: destination.watermark,
            last_exported_at: destination.last_exported_at,
            last_error: destination.last_error,
            created_at: destination.created_at,
            updated_at: destination.updated_at,
        }
    }
}

/// What the test write reported. The provider's status is its HTTP status, never its body.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceExportTestView {
    pub is_ok: bool,
    pub status: u16,
}

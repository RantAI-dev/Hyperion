//! S3-compatible export destinations: where a project's traces go, on what schedule, and how far
//! the worker has got. The credentials are sealed columns and are never serialized.
use chrono::{DateTime, Utc};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, sqlx::FromRow, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TraceExportDestination {
    pub id: Uuid,
    pub org_id: Uuid,
    pub project_id: Uuid,
    pub endpoint: String,
    pub region: String,
    pub bucket: String,
    pub prefix: String,
    /// AES-256-GCM `nonce || ciphertext`; never leaves the server, so it is never serialized.
    #[serde(skip_serializing)]
    pub access_key_id_ciphertext: Vec<u8>,
    /// AES-256-GCM `nonce || ciphertext`; never leaves the server, so it is never serialized.
    #[serde(skip_serializing)]
    pub secret_access_key_ciphertext: Vec<u8>,
    /// The access key id's last four characters as `"…WXYZ"`, written at save time.
    pub credential_hint: String,
    pub path_style: bool,
    /// `hourly` or `daily`; validated by the table's check constraint.
    pub schedule: String,
    pub is_enabled: bool,
    /// The start of the next window to export. Moved only after both objects upload.
    #[serde(serialize_with = "crate::time::serialize")]
    pub watermark: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize_option")]
    pub last_exported_at: Option<DateTime<Utc>>,
    /// A short fixed sentence for the UI when the queue gave up; never upstream text.
    pub last_error: Option<String>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "crate::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

//! Wire views for monitors and webhooks, as `packages/sdk/src/types/operations.ts`.
use chrono::{DateTime, Utc};
use hyperion_db::models::monitor::{AlertWithSlo, Slo, Webhook, WebhookDelivery};
use serde::Serialize;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SloView {
    pub id: Uuid,
    pub project_id: Uuid,
    pub target_id: Option<Uuid>,
    pub name: String,
    pub indicator: String,
    pub comparator: String,
    pub objective: f64,
    pub window_minutes: i32,
    pub is_enabled: bool,
    pub state: String,
    pub last_value: Option<f64>,
    /// True when `last_value` is a lower bound: the cost mean counts priced traces only.
    pub is_value_partial: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub last_evaluated_at: Option<DateTime<Utc>>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<Slo> for SloView {
    fn from(slo: Slo) -> Self {
        Self {
            id: slo.id,
            project_id: slo.project_id,
            target_id: slo.target_id,
            name: slo.name,
            indicator: slo.indicator,
            comparator: slo.comparator,
            objective: slo.objective,
            window_minutes: slo.window_minutes,
            is_enabled: slo.is_enabled,
            state: slo.state,
            last_value: slo.last_value,
            is_value_partial: slo.is_value_partial,
            last_evaluated_at: slo.last_evaluated_at,
            created_at: slo.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SloRefView {
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AlertView {
    pub id: Uuid,
    pub slo_id: Uuid,
    pub state: String,
    pub value: Option<f64>,
    /// True when `value` is a lower bound: the cost mean counts priced traces only.
    pub is_value_partial: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub fired_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize_option")]
    pub resolved_at: Option<DateTime<Utc>>,
    pub slo: SloRefView,
}

impl From<AlertWithSlo> for AlertView {
    fn from(alert: AlertWithSlo) -> Self {
        Self {
            id: alert.id,
            slo_id: alert.slo_id,
            state: alert.state,
            value: alert.value,
            is_value_partial: alert.is_value_partial,
            fired_at: alert.fired_at,
            resolved_at: alert.resolved_at,
            slo: SloRefView {
                id: alert.slo_id,
                name: alert.slo_name,
            },
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookView {
    pub id: Uuid,
    pub url: String,
    pub event_types: Vec<String>,
    pub is_enabled: bool,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<Webhook> for WebhookView {
    fn from(webhook: Webhook) -> Self {
        Self {
            id: webhook.id,
            url: webhook.url,
            event_types: webhook.event_types,
            is_enabled: webhook.is_enabled,
            created_at: webhook.created_at,
        }
    }
}

/// A new webhook and the signing secret, which this response shows once.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookCreatedView {
    pub webhook: WebhookView,
    pub secret: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WebhookDeliveryView {
    pub id: Uuid,
    pub webhook_id: Uuid,
    pub event_id: Uuid,
    pub event_type: String,
    pub status: String,
    pub attempts: i32,
    pub response_status: Option<i32>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<WebhookDelivery> for WebhookDeliveryView {
    fn from(delivery: WebhookDelivery) -> Self {
        Self {
            id: delivery.id,
            webhook_id: delivery.webhook_id,
            event_id: delivery.event_id,
            event_type: delivery.event_type,
            status: delivery.status,
            attempts: delivery.attempts,
            response_status: delivery.response_status,
            created_at: delivery.created_at,
        }
    }
}

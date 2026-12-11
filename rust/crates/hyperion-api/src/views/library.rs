//! Wire views for datasets, prompts, judges and annotation, as `packages/sdk/src/types/operations.ts`.
use std::collections::BTreeMap;

use chrono::{DateTime, Utc};
use hyperion_core::JudgeConfig;
use hyperion_db::models::library::{
    AnnotationItemDetail, AnnotationLabel, AnnotationQueue, CalibrationItem, Dataset, DatasetItem,
    Judge, Prompt, PromptLabelEvent, PromptVersion,
};
use serde::Serialize;
use serde_json::Value;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetView {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub description: String,
    pub version: i32,
    pub item_count: i64,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl DatasetView {
    #[must_use]
    pub fn new(dataset: Dataset, item_count: i64) -> Self {
        Self {
            id: dataset.id,
            key: dataset.key,
            name: dataset.name,
            description: dataset.description,
            version: dataset.version,
            item_count,
            created_at: dataset.created_at,
            updated_at: dataset.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetItemView {
    pub id: Uuid,
    pub input: Value,
    pub expected: Option<String>,
    pub context: Value,
    pub metadata: Value,
    pub source_trace_id: Option<String>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<DatasetItem> for DatasetItemView {
    fn from(item: DatasetItem) -> Self {
        Self {
            id: item.id,
            input: item.input,
            expected: item.expected,
            context: item.context,
            metadata: item.metadata,
            source_trace_id: item.source_trace_id,
            created_at: item.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DatasetDetailView {
    #[serde(flatten)]
    pub dataset: DatasetView,
    pub items: Vec<DatasetItemView>,
    pub next_cursor: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptView {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub description: String,
    pub latest_version: Option<i32>,
    pub labels: BTreeMap<String, i32>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub updated_at: DateTime<Utc>,
}

impl PromptView {
    #[must_use]
    pub fn new(
        prompt: &Prompt,
        latest_version: Option<i32>,
        labels: BTreeMap<String, i32>,
    ) -> Self {
        Self {
            id: prompt.id,
            key: prompt.key.clone(),
            name: prompt.name.clone(),
            description: prompt.description.clone(),
            latest_version,
            labels,
            created_at: prompt.created_at,
            updated_at: prompt.updated_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptVersionView {
    pub id: Uuid,
    pub version: i32,
    pub template: Value,
    /// The `{{ name }}` variables the template interpolates, as the server scanned them.
    pub variables: Vec<String>,
    pub model: Option<String>,
    pub params: Value,
    pub note: String,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<PromptVersion> for PromptVersionView {
    fn from(version: PromptVersion) -> Self {
        let model = version
            .config
            .get("model")
            .and_then(Value::as_str)
            .map(str::to_owned);
        let mut params = version.config.clone();
        if let Some(map) = params.as_object_mut() {
            map.remove("model");
        } else {
            params = Value::Object(serde_json::Map::new());
        }
        Self {
            id: version.id,
            version: version.version,
            template: version.template,
            variables: version.variables,
            model,
            params,
            note: version.commit_message,
            created_at: version.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptDetailView {
    #[serde(flatten)]
    pub prompt: PromptView,
    pub versions: Vec<PromptVersionView>,
}

/// Who moved a label, as the history reads it back.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptLabelActorView {
    /// `user` or `api_key`.
    pub kind: String,
    pub id: Uuid,
    pub name: String,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PromptLabelEventView {
    pub label: String,
    /// The version the label began pointing at; `null` for a deletion.
    pub version: Option<i32>,
    /// The version it pointed at before this move; `null` when the label was new.
    pub previous_version: Option<i32>,
    pub actor: PromptLabelActorView,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<PromptLabelEvent> for PromptLabelEventView {
    fn from(event: PromptLabelEvent) -> Self {
        Self {
            label: event.label,
            version: event.version,
            previous_version: event.previous_version,
            actor: PromptLabelActorView {
                kind: event.actor_kind,
                id: event.actor_id,
                name: event.actor_name,
            },
            created_at: event.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct JudgeView {
    pub id: Uuid,
    pub key: String,
    pub name: String,
    pub provider: String,
    pub model: String,
    pub config: JudgeConfig,
    pub is_default: bool,
    pub agreement: Option<Value>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<Judge> for JudgeView {
    fn from(judge: Judge) -> Self {
        Self {
            id: judge.id,
            key: judge.key,
            name: judge.name,
            provider: judge.provider,
            model: judge.model,
            config: JudgeConfig::from_stored(&judge.config),
            is_default: judge.is_default,
            agreement: judge.agreement,
            created_at: judge.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CalibrationItemView {
    pub id: Uuid,
    pub judge_id: Uuid,
    pub assertion: Value,
    pub input: String,
    pub output: String,
    pub context: Value,
    pub expected: Option<String>,
    pub human_value: f64,
    pub judge_value: Option<f64>,
    pub judge_reason: Option<String>,
    /// The judge template this item was copied from; null for hand-made items.
    pub template: Option<TemplateRefView>,
    pub tool_calls: Value,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

/// A calibration item's template origin.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TemplateRefView {
    pub key: String,
    pub version: i32,
    pub language: String,
}

impl From<CalibrationItem> for CalibrationItemView {
    fn from(item: CalibrationItem) -> Self {
        let template = match (&item.template_key, &item.template_version, &item.language) {
            (Some(key), Some(version), Some(language)) => Some(TemplateRefView {
                key: key.clone(),
                version: *version,
                language: language.clone(),
            }),
            _ => None,
        };
        Self {
            id: item.id,
            judge_id: item.judge_id,
            assertion: item.assertion,
            input: item.input,
            output: item.output,
            context: item.context,
            expected: item.expected,
            human_value: item.human_value,
            judge_value: item.judge_value,
            judge_reason: item.judge_reason,
            template,
            tool_calls: item.tool_calls,
            created_at: item.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationQueueView {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    pub rubric: Value,
    pub pending_count: i64,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl AnnotationQueueView {
    #[must_use]
    pub fn new(queue: &AnnotationQueue, pending_count: i64) -> Self {
        Self {
            id: queue.id,
            name: queue.name.clone(),
            description: queue.description.clone(),
            rubric: queue.rubric.clone(),
            pending_count,
            created_at: queue.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationItemView {
    pub id: Uuid,
    pub queue_id: Uuid,
    pub trace_id: Option<String>,
    pub trial_id: Option<Uuid>,
    pub input: Option<String>,
    pub output: Option<String>,
    pub expected: Option<String>,
    pub reason: String,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<AnnotationItemDetail> for AnnotationItemView {
    fn from(item: AnnotationItemDetail) -> Self {
        let reason = item
            .origin
            .get("reason")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        Self {
            id: item.id,
            queue_id: item.queue_id,
            trace_id: item.trace_id,
            trial_id: item.trial_id,
            input: item.input,
            output: item.output,
            expected: item.expected,
            reason,
            created_at: item.created_at,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AnnotationLabelView {
    pub id: Uuid,
    pub item_id: Uuid,
    pub user_id: Uuid,
    pub values: Value,
    pub comment: Option<String>,
    #[serde(serialize_with = "hyperion_db::time::serialize")]
    pub created_at: DateTime<Utc>,
}

impl From<AnnotationLabel> for AnnotationLabelView {
    fn from(label: AnnotationLabel) -> Self {
        Self {
            id: label.id,
            item_id: label.item_id,
            user_id: label.user_id,
            values: label.values,
            comment: label.comment,
            created_at: label.created_at,
        }
    }
}

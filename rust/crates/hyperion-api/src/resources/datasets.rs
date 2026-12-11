//! Datasets: their items, JSONL/CSV import and export, and turning items into suite cases.
use std::collections::BTreeMap;

use axum::body::{Body, Bytes};
use axum::extract::State;
use axum::http::header::{CONTENT_DISPOSITION, CONTENT_TYPE};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post};
use axum::{Json, Router};
use hyperion_core::{CaseInput, CasePolicy, CaseSpec, Message};
use hyperion_db::models::library::Dataset;
use hyperion_db::page::Cursor;
use hyperion_db::repo::{cases, datasets};
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

use crate::access::{Need, ProjectAccess};
use crate::error::{ApiResult, AppError};
use crate::extract::{JsonBody, List, PaginationQuery, PathParams, QueryParams, RawBody};
use crate::resources::cases::writable_case_suite;
use crate::resources::common::{self, Validation};
use crate::state::AppState;
use crate::views::library::{DatasetDetailView, DatasetItemView, DatasetView};
use crate::views::suite::CaseView;
use hyperion_db::repo::suites;

/// The most items one insert may carry.
const MAX_ITEMS_PER_REQUEST: usize = 1_000;
/// The first page of items a dataset detail carries.
const DETAIL_ITEMS: u32 = 500;
/// How many items one export chunk reads, in its own transaction. An export never holds the whole
/// dataset in memory and never holds one transaction open for its whole length.
const EXPORT_CHUNK: u32 = 1_000;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route(
            "/v1/projects/{projectId}/datasets",
            get(list_datasets).post(create_dataset),
        )
        .route(
            "/v1/projects/{projectId}/datasets/{datasetId}",
            get(get_dataset),
        )
        .route(
            "/v1/projects/{projectId}/datasets/{datasetId}/items",
            post(add_items),
        )
        .route(
            "/v1/projects/{projectId}/datasets/{datasetId}/items/{itemId}",
            axum::routing::delete(delete_item),
        )
        .route(
            "/v1/projects/{projectId}/datasets/{datasetId}/import",
            post(import),
        )
        .route(
            "/v1/projects/{projectId}/datasets/{datasetId}/export.jsonl",
            get(export),
        )
        .route(
            "/v1/projects/{projectId}/datasets/{datasetId}/to-suite",
            post(to_suite),
        )
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewDatasetRequest {
    key: String,
    name: String,
    #[serde(default)]
    description: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct NewItemsRequest {
    items: Vec<ItemInput>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ItemInput {
    input: Value,
    #[serde(default)]
    expected: Option<String>,
    #[serde(default)]
    context: Option<Value>,
    #[serde(default)]
    metadata: Option<Value>,
    #[serde(default)]
    source_trace_id: Option<String>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
struct ToSuiteRequest {
    suite_id: Uuid,
    #[serde(default, rename = "assert")]
    assertions: Option<Vec<hyperion_core::Assertion>>,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DatasetPath {
    dataset_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DatasetItemPath {
    dataset_id: Uuid,
    item_id: Uuid,
}

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
struct DetailQuery {
    #[serde(default)]
    cursor: Option<String>,
}

/// A validated item, owned so the handler can insert a whole batch in one transaction.
struct StoredItem {
    input: Value,
    expected: Option<String>,
    context: Value,
    metadata: Value,
    source_trace_id: Option<String>,
}

/// What one value of an import item got wrong: its API field name and a sentence for the caller.
struct ItemError {
    field: &'static str,
    message: String,
}

/// One bad row or value of an import. `index` is the zero-based line the row starts on (the CSV
/// header is line 0); `field` is the item's API field name when only one value is wrong.
struct ImportProblem {
    index: usize,
    field: Option<&'static str>,
    message: String,
}

async fn list_datasets(
    State(state): State<AppState>,
    access: ProjectAccess,
    QueryParams(page): QueryParams<PaginationQuery>,
) -> ApiResult<Json<List<DatasetView>>> {
    access.require(Need::Read)?;
    let request = page.request()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let page =
        datasets::list_with_counts(&mut tx, access.org_id, access.project_id, &request).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: page
            .data
            .into_iter()
            .map(|row| DatasetView::new(row.dataset, row.item_count))
            .collect(),
        next_cursor: page.next_cursor,
    }))
}

async fn create_dataset(
    State(state): State<AppState>,
    access: ProjectAccess,
    JsonBody(request): JsonBody<NewDatasetRequest>,
) -> ApiResult<(StatusCode, Json<DatasetView>)> {
    access.require(Need::Write)?;
    let key = request.key.trim().to_owned();
    let name = request.name.trim().to_owned();
    let description = request.description.unwrap_or_default().trim().to_owned();
    let mut check = Validation::new();
    check_key(&mut check, &key);
    check.name("/name", &name, 200);
    check.finish()?;

    let mut tx = state.db().tenant(access.org_id).await?;
    if datasets::by_key(&mut tx, access.org_id, access.project_id, &key)
        .await?
        .is_some()
    {
        return Err(AppError::conflict(
            "A dataset with this key already exists.",
        ));
    }
    let dataset = datasets::create(
        &mut tx,
        &datasets::NewDataset {
            org_id: access.org_id,
            project_id: access.project_id,
            key: &key,
            name: &name,
            description: &description,
        },
    )
    .await?;
    tx.commit().await?;
    Ok((StatusCode::CREATED, Json(DatasetView::new(dataset, 0))))
}

async fn get_dataset(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<DatasetPath>,
    QueryParams(query): QueryParams<DetailQuery>,
) -> ApiResult<Json<DatasetDetailView>> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let dataset = resolve(&mut tx, &access, path.dataset_id).await?;
    let count = datasets::item_count(&mut tx, access.org_id, dataset.id).await?;
    let cursor = query
        .cursor
        .as_deref()
        .map(Cursor::decode)
        .transpose()
        .map_err(AppError::from)?;
    let request = hyperion_db::PageRequest {
        limit: DETAIL_ITEMS,
        cursor,
    };
    let page = datasets::list_items(&mut tx, access.org_id, dataset.id, &request).await?;
    tx.commit().await?;
    Ok(Json(DatasetDetailView {
        dataset: DatasetView::new(dataset, count),
        items: page.data.into_iter().map(DatasetItemView::from).collect(),
        next_cursor: page.next_cursor,
    }))
}

async fn add_items(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<DatasetPath>,
    JsonBody(request): JsonBody<NewItemsRequest>,
) -> ApiResult<Json<List<DatasetItemView>>> {
    access.require(Need::Write)?;
    if request.items.len() > MAX_ITEMS_PER_REQUEST {
        return Err(AppError::field(
            "/items",
            format!("Use at most {MAX_ITEMS_PER_REQUEST} items per request."),
        ));
    }
    if request.items.is_empty() {
        return Err(AppError::field("/items", "Send at least one item."));
    }
    let mut stored = Vec::with_capacity(request.items.len());
    let mut errors = Vec::new();
    for (index, item) in request.items.into_iter().enumerate() {
        match store(item) {
            Ok(item) => stored.push(item),
            Err(error) => errors.push(crate::api_error::FieldError {
                field: format!("/items/{index}/{}", error.field),
                code: "invalid_request",
                message: error.message,
            }),
        }
    }
    if !errors.is_empty() {
        return Err(AppError::fields(errors));
    }

    let mut tx = state.db().tenant(access.org_id).await?;
    let dataset = resolve(&mut tx, &access, path.dataset_id).await?;
    let dataset = datasets::bump_version(&mut tx, access.org_id, dataset.id).await?;
    let added = insert_items(&mut tx, &dataset, &stored).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: added.into_iter().map(DatasetItemView::from).collect(),
        next_cursor: None,
    }))
}

async fn delete_item(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<DatasetItemPath>,
) -> ApiResult<StatusCode> {
    access.require(Need::Write)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let dataset = resolve(&mut tx, &access, path.dataset_id).await?;
    let dataset = datasets::bump_version(&mut tx, access.org_id, dataset.id).await?;
    let removed = datasets::remove_item(
        &mut tx,
        access.org_id,
        dataset.id,
        path.item_id,
        dataset.version,
    )
    .await?;
    tx.commit().await?;
    if !removed {
        return Err(AppError::not_found());
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn import(
    State(state): State<AppState>,
    access: ProjectAccess,
    headers: HeaderMap,
    PathParams(path): PathParams<DatasetPath>,
    RawBody(body): RawBody,
) -> ApiResult<Json<List<DatasetItemView>>> {
    access.require(Need::Write)?;
    let text = std::str::from_utf8(&body)
        .map_err(|_| AppError::field("", "Send the import as UTF-8 text."))?;
    // A spreadsheet exports UTF-8 with a byte-order mark; it is not part of the first header.
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let format = import_format(&headers, text);
    let stored = match format {
        ImportFormat::Jsonl => parse_jsonl(text),
        ImportFormat::Csv => parse_csv(text),
    }?;
    if stored.is_empty() {
        return Err(AppError::field("", "The import has no rows."));
    }

    let mut tx = state.db().tenant(access.org_id).await?;
    let dataset = resolve(&mut tx, &access, path.dataset_id).await?;
    let dataset = datasets::bump_version(&mut tx, access.org_id, dataset.id).await?;
    let added = insert_items(&mut tx, &dataset, &stored).await?;
    tx.commit().await?;
    Ok(Json(List {
        data: added.into_iter().map(DatasetItemView::from).collect(),
        next_cursor: None,
    }))
}

async fn export(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<DatasetPath>,
) -> ApiResult<Response> {
    access.require(Need::Read)?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let dataset = resolve(&mut tx, &access, path.dataset_id).await?;
    tx.commit().await?;

    // Each step reads one chunk; `Finished` ends the stream, after the last chunk or after a
    // failure that already reached the client as a broken body.
    let chunks = futures::stream::unfold(
        (state.clone(), access.org_id, dataset.id, ExportStep::Start),
        |(state, org_id, dataset_id, step)| async move {
            let cursor = match step {
                ExportStep::Start => None,
                ExportStep::After(cursor) => Some(cursor),
                ExportStep::Finished => return None,
            };
            match export_chunk(&state, org_id, dataset_id, cursor).await {
                Ok(Some((bytes, Some(next_cursor)))) => Some((
                    Ok::<Bytes, std::io::Error>(Bytes::from(bytes)),
                    (state, org_id, dataset_id, ExportStep::After(next_cursor)),
                )),
                Ok(Some((bytes, None))) => Some((
                    Ok::<Bytes, std::io::Error>(Bytes::from(bytes)),
                    (state, org_id, dataset_id, ExportStep::Finished),
                )),
                Ok(None) => None,
                Err(error) => {
                    tracing::error!(error = ?error, "exporting a dataset failed mid-stream");
                    Some((
                        Err(std::io::Error::other("the dataset export failed")),
                        (state, org_id, dataset_id, ExportStep::Finished),
                    ))
                }
            }
        },
    );
    let body = Body::from_stream(chunks);
    let mut response = body.into_response();
    response.headers_mut().insert(
        CONTENT_TYPE,
        HeaderValue::from_static("application/x-ndjson; charset=utf-8"),
    );
    if let Ok(value) = HeaderValue::from_str(&format!(
        "attachment; filename=\"{}-v{}.jsonl\"",
        dataset.key, dataset.version
    )) {
        response.headers_mut().insert(CONTENT_DISPOSITION, value);
    }
    Ok(response)
}

/// Where the export stream is: before the first chunk, after a chunk, or done.
enum ExportStep {
    Start,
    After(Cursor),
    Finished,
}

/// One keyset-paged chunk of an export, read and committed in its own short tenant transaction.
/// `None` means the dataset has no more items. Items are ordered by `(created_at, id)`, so the
/// lines come out in insertion order.
///
/// # Errors
/// A database or serialisation failure.
async fn export_chunk(
    state: &AppState,
    org_id: Uuid,
    dataset_id: Uuid,
    cursor: Option<Cursor>,
) -> ApiResult<Option<(Vec<u8>, Option<Cursor>)>> {
    let mut tx = state.db().tenant(org_id).await?;
    let request = hyperion_db::PageRequest {
        limit: EXPORT_CHUNK,
        cursor,
    };
    let page = datasets::list_items(&mut tx, org_id, dataset_id, &request).await?;
    tx.commit().await?;
    if page.data.is_empty() {
        return Ok(None);
    }
    let mut body = Vec::new();
    for item in page.data {
        let line = serde_json::to_vec(&DatasetItemView::from(item)).map_err(|error| {
            tracing::error!(error = %error, "serialising a dataset item failed");
            AppError::internal()
        })?;
        body.extend_from_slice(&line);
        body.push(b'\n');
    }
    let next = page
        .next_cursor
        .as_deref()
        .map(Cursor::decode)
        .transpose()
        .map_err(AppError::from)?;
    Ok(Some((body, next)))
}

async fn to_suite(
    State(state): State<AppState>,
    access: ProjectAccess,
    PathParams(path): PathParams<DatasetPath>,
    JsonBody(request): JsonBody<ToSuiteRequest>,
) -> ApiResult<(StatusCode, Json<List<CaseView>>)> {
    access.require(Need::Write)?;
    let assertions = request.assertions.unwrap_or_default();
    let mut check = Validation::new();
    common::check_assertions_for_server(
        &mut check,
        "/assert",
        &assertions,
        state.config().allow_private_networks,
    );
    check.finish()?;
    let mut tx = state.db().tenant(access.org_id).await?;
    let dataset = resolve(&mut tx, &access, path.dataset_id).await?;
    // The same check `POST …/suites/{id}/cases` applies, so to-suite cannot reach a suite that a
    // direct case write would refuse.
    let suite = writable_case_suite(&mut tx, &access, request.suite_id).await?;
    let defaults = suites::to_spec(&mut tx, access.org_id, suite.id)
        .await?
        .defaults;
    let items = datasets::all_items(&mut tx, access.org_id, dataset.id).await?;
    if items.is_empty() {
        return Err(AppError::field(
            "/datasetId",
            "This dataset has no items to turn into cases.",
        ));
    }
    let existing = cases::list(&mut tx, access.org_id, suite.id, true).await?;
    let mut position = existing
        .iter()
        .map(|case| case.position)
        .max()
        .map_or(0, |position| position.saturating_add(1));
    let mut created = Vec::with_capacity(items.len());
    for item in items {
        let input = case_input(&item.input)?;
        let spec = CaseSpec {
            key: item.id.to_string(),
            description: None,
            input: Some(input),
            simulate: None,
            attack: None,
            vars: BTreeMap::new(),
            expected: item.expected.clone(),
            context: string_list(&item.context),
            assert: assertions.clone(),
            tags: Vec::new(),
            policy: CasePolicy::Default,
            trials: None,
            source_trace_id: item.source_trace_id.clone(),
        };
        let mut check = Validation::new();
        common::check_case(&mut check, "/spec", &spec, &defaults);
        common::check_assertions_for_server(
            &mut check,
            "/assert",
            &assertions,
            state.config().allow_private_networks,
        );
        check.finish()?;
        let case = cases::create(&mut tx, Some(access.org_id), suite.id, &spec, position).await?;
        position = position.saturating_add(1);
        created.push(CaseView::from(case));
    }
    tx.commit().await?;
    Ok((
        StatusCode::CREATED,
        Json(List {
            data: created,
            next_cursor: None,
        }),
    ))
}

/// The dataset a session may read: its project must be the one in the URL.
///
/// # Errors
/// `404 not_found` when it is not this tenant's or another project's.
pub(crate) async fn resolve(
    conn: &mut PgConnection,
    access: &ProjectAccess,
    id: Uuid,
) -> ApiResult<Dataset> {
    datasets::get(conn, access.org_id, id)
        .await?
        .filter(|dataset| dataset.project_id == access.project_id)
        .ok_or_else(AppError::not_found)
}

fn check_key(check: &mut Validation, key: &str) {
    let valid = !key.is_empty()
        && key.chars().count() <= 100
        && key
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || matches!(character, '-' | '_'));
    if !valid {
        check.push(
            "/key",
            "Use 1 to 100 letters, digits, dashes or underscores.",
        );
    }
}

fn store(item: ItemInput) -> Result<StoredItem, ItemError> {
    if let Value::String(text) = &item.input {
        if text.trim().is_empty() {
            return Err(ItemError {
                field: "input",
                message: "An item input must not be empty.".to_owned(),
            });
        }
    } else if let Value::Array(messages) = &item.input {
        if messages.is_empty() {
            return Err(ItemError {
                field: "input",
                message: "An item input needs at least one message.".to_owned(),
            });
        }
        serde_json::from_value::<Vec<Message>>(item.input.clone()).map_err(|_| ItemError {
            field: "input",
            message: "An item input is a string or a list of messages.".to_owned(),
        })?;
    } else {
        return Err(ItemError {
            field: "input",
            message: "An item input is a string or a list of messages.".to_owned(),
        });
    }
    let context = match item.context.unwrap_or(Value::Array(Vec::new())) {
        Value::Array(values) => {
            if values.iter().any(|value| !value.is_string()) {
                return Err(ItemError {
                    field: "context",
                    message: "Context is a list of strings.".to_owned(),
                });
            }
            Value::Array(values)
        }
        _ => {
            return Err(ItemError {
                field: "context",
                message: "Context is a list of strings.".to_owned(),
            });
        }
    };
    let metadata = match item
        .metadata
        .unwrap_or_else(|| Value::Object(Default::default()))
    {
        Value::Object(map) => Value::Object(map),
        _ => {
            return Err(ItemError {
                field: "metadata",
                message: "Metadata is a JSON object.".to_owned(),
            });
        }
    };
    Ok(StoredItem {
        input: item.input,
        expected: item.expected,
        context,
        metadata,
        source_trace_id: item.source_trace_id,
    })
}

async fn insert_items(
    conn: &mut PgConnection,
    dataset: &Dataset,
    stored: &[StoredItem],
) -> ApiResult<Vec<hyperion_db::models::library::DatasetItem>> {
    let new: Vec<datasets::NewDatasetItem<'_>> = stored
        .iter()
        .map(|item| datasets::NewDatasetItem {
            input: &item.input,
            expected: item.expected.as_deref(),
            context: &item.context,
            metadata: &item.metadata,
            source_trace_id: item.source_trace_id.as_deref(),
        })
        .collect();
    Ok(datasets::add_items(conn, dataset.org_id, dataset.id, dataset.version, &new).await?)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ImportFormat {
    Jsonl,
    Csv,
}

fn import_format(headers: &HeaderMap, text: &str) -> ImportFormat {
    let content_type = headers
        .get(CONTENT_TYPE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_default()
        .to_ascii_lowercase();
    if content_type.contains("csv") {
        return ImportFormat::Csv;
    }
    if content_type.contains("jsonl") || content_type.contains("ndjson") {
        return ImportFormat::Jsonl;
    }
    if text.trim_start().starts_with('{') {
        ImportFormat::Jsonl
    } else {
        ImportFormat::Csv
    }
}

/// JSONL import: one JSON object per line, blank lines skipped and unknown keys ignored so a line
/// this API exported imports back unchanged. `input` is required; `context` defaults to `[]` and
/// `metadata` to `{}` when absent.
fn parse_jsonl(text: &str) -> ApiResult<Vec<StoredItem>> {
    let mut stored = Vec::new();
    let mut problems = Vec::new();
    for (index, line) in text.lines().enumerate() {
        if line.trim().is_empty() {
            continue;
        }
        let value: Value = match serde_json::from_str(line) {
            Ok(value) => value,
            Err(_) => {
                problems.push(row_problem(index));
                continue;
            }
        };
        let Some(object) = value.as_object() else {
            problems.push(row_problem(index));
            continue;
        };
        match item_from_object(object) {
            Ok(item) => stored.push(item),
            Err(error) => problems.push(value_problem(index, error)),
        }
    }
    import_result(stored, problems)
}

/// One JSONL row as the API names its fields. Unknown keys are ignored so an exported line, which
/// also carries `id` and `createdAt`, imports back unchanged.
fn item_from_object(object: &serde_json::Map<String, Value>) -> Result<StoredItem, ItemError> {
    let Some(input) = object.get("input") else {
        return Err(ItemError {
            field: "input",
            message: "An item input is required.".to_owned(),
        });
    };
    let expected = match object.get("expected") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => {
            return Err(ItemError {
                field: "expected",
                message: "An expected value is a string.".to_owned(),
            });
        }
    };
    let context = match object.get("context") {
        None | Some(Value::Null) => Value::Array(Vec::new()),
        Some(value) => value.clone(),
    };
    let metadata = match object.get("metadata") {
        None | Some(Value::Null) => Value::Object(Default::default()),
        Some(value) => value.clone(),
    };
    let source_trace_id = match object.get("sourceTraceId") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => {
            return Err(ItemError {
                field: "sourceTraceId",
                message: "A source trace id is a string.".to_owned(),
            });
        }
    };
    store(ItemInput {
        input: input.clone(),
        expected,
        context: Some(context),
        metadata: Some(metadata),
        source_trace_id,
    })
}

/// CSV import: `input` is required and `expected`, `context`, `metadata`, `sourceTraceId` are
/// optional, in any order and matched case-insensitively with `_`, `-` and spaces ignored. An
/// absent or empty `context` cell is `[]`; a present one is a JSON array or a `|`-separated list.
/// An absent or empty `metadata` cell is `{}`; a present one must be a JSON object. Only a cell
/// that is present and is not its JSON shape is an error.
fn parse_csv(text: &str) -> ApiResult<Vec<StoredItem>> {
    let mut records = csv_records(text)?.into_iter();
    let Some((_, headers)) = records.next() else {
        return Err(AppError::field("", "The CSV has no header row."));
    };
    let mut columns: BTreeMap<String, usize> = BTreeMap::new();
    for (index, name) in headers.iter().enumerate() {
        columns.insert(normalize_header(name), index);
    }
    if !columns.contains_key("input") {
        return Err(AppError::field("", "The CSV needs an input column."));
    }
    let mut stored = Vec::new();
    let mut problems = Vec::new();
    for (line_number, fields) in records {
        let index = line_number.saturating_sub(1);
        let value = |name: &str| -> Option<&str> {
            columns
                .get(name)
                .and_then(|column| fields.get(*column))
                .map(|text| text.trim())
                .filter(|text| !text.is_empty())
        };
        let Some(input) = value("input") else {
            problems.push(ImportProblem {
                index,
                field: Some("input"),
                message: "This row needs an input.".to_owned(),
            });
            continue;
        };
        let context = match value("context") {
            None => Value::Array(Vec::new()),
            Some(text) => context_from_csv(text),
        };
        let metadata = match value("metadata") {
            None => Value::Object(Default::default()),
            Some(text) => metadata_from_csv(text),
        };
        if context.is_null() {
            problems.push(ImportProblem {
                index,
                field: Some("context"),
                message: "Context is not valid JSON.".to_owned(),
            });
            continue;
        }
        if metadata.is_null() {
            problems.push(ImportProblem {
                index,
                field: Some("metadata"),
                message: "Metadata is not a JSON object.".to_owned(),
            });
            continue;
        }
        let item = ItemInput {
            input: Value::String(input.to_owned()),
            expected: value("expected").map(str::to_owned),
            context: Some(context),
            metadata: Some(metadata),
            source_trace_id: value("sourcetraceid").map(str::to_owned),
        };
        match store(item) {
            Ok(item) => stored.push(item),
            Err(error) => problems.push(value_problem(index, error)),
        }
    }
    import_result(stored, problems)
}

/// Splits CSV records with quoted fields, escaped quotes (`""`), commas inside quotes and quoted
/// newlines. Returns each record's first line (1-based) and its fields. No dependency for the four
/// rules the import needs.
fn csv_records(text: &str) -> ApiResult<Vec<(usize, Vec<String>)>> {
    let mut records = Vec::new();
    let mut fields = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut line = 1_usize;
    let mut record_line = 1_usize;
    let mut chars = text.chars().peekable();
    while let Some(character) = chars.next() {
        if in_quotes {
            match character {
                '"' if chars.peek() == Some(&'"') => {
                    chars.next();
                    field.push('"');
                }
                '"' => in_quotes = false,
                '\n' => {
                    line = line.saturating_add(1);
                    field.push('\n');
                }
                '\r' => {}
                other => field.push(other),
            }
            continue;
        }
        match character {
            '"' if field.is_empty() => in_quotes = true,
            ',' => fields.push(std::mem::take(&mut field)),
            '\r' => {}
            '\n' => {
                fields.push(std::mem::take(&mut field));
                records.push((record_line, std::mem::take(&mut fields)));
                line = line.saturating_add(1);
                record_line = line;
            }
            other => field.push(other),
        }
    }
    if in_quotes {
        return Err(AppError::field("", "A quoted CSV field is not closed."));
    }
    if !field.is_empty() || !fields.is_empty() {
        fields.push(field);
        records.push((record_line, fields));
    }
    Ok(records)
}

fn context_from_csv(text: &str) -> Value {
    if text.starts_with('[') {
        return serde_json::from_str(text).unwrap_or(Value::Null);
    }
    Value::Array(
        text.split('|')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(|part| Value::String(part.to_owned()))
            .collect(),
    )
}

fn metadata_from_csv(text: &str) -> Value {
    serde_json::from_str(text).unwrap_or(Value::Null)
}

fn normalize_header(name: &str) -> String {
    name.chars()
        .filter(|character| !matches!(character, '_' | ' ' | '-'))
        .flat_map(char::to_lowercase)
        .collect()
}

fn row_problem(index: usize) -> ImportProblem {
    ImportProblem {
        index,
        field: None,
        message: "This line is not a JSON object with an input.".to_owned(),
    }
}

fn value_problem(index: usize, error: ItemError) -> ImportProblem {
    ImportProblem {
        index,
        field: Some(error.field),
        message: error.message,
    }
}

fn import_result(
    stored: Vec<StoredItem>,
    problems: Vec<ImportProblem>,
) -> ApiResult<Vec<StoredItem>> {
    if problems.is_empty() {
        return Ok(stored);
    }
    let errors: Vec<crate::api_error::FieldError> = problems
        .iter()
        .map(|problem| crate::api_error::FieldError {
            field: match problem.field {
                Some(field) => format!("/{}/{}", problem.index, field),
                None => format!("/{}", problem.index),
            },
            code: "invalid_request",
            message: problem.message.clone(),
        })
        .collect();
    let lines: Vec<Value> = problems
        .iter()
        .map(|problem| {
            serde_json::json!({"line": problem.index.saturating_add(1), "message": problem.message})
        })
        .collect();
    Err(AppError::fields(errors).details(serde_json::json!({"errors": lines})))
}

fn string_list(value: &Value) -> Vec<String> {
    value
        .as_array()
        .map(|items| {
            items
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect()
        })
        .unwrap_or_default()
}

fn case_input(value: &Value) -> ApiResult<CaseInput> {
    match value {
        Value::String(text) => Ok(CaseInput::Text(text.clone())),
        Value::Array(_) => serde_json::from_value::<Vec<Message>>(value.clone())
            .map(CaseInput::Messages)
            .map_err(|_| {
                AppError::field("input", "An item input is a string or a list of messages.")
            }),
        _ => Err(AppError::field(
            "input",
            "An item input is a string or a list of messages.",
        )),
    }
}

//! From a tool call to one API request, and the answer back to text.
//!
//! Each arm builds the request the REST API defines and hands the response back as text content.
//! A `2xx` body is the result, whatever it is; a `4xx` or `5xx` body is an error result carrying
//! the API's `code`, `message` and field errors, and a backend that cannot reach the API is also
//! a tool error — never a protocol error, never a panic. Validation stays with the API: the arms
//! check only the arguments a request path cannot be built without, and forward the rest.

mod production;
mod redteam;
mod targets;
#[cfg(test)]
mod test_backend;

use rmcp::model::{CallToolResult, ContentBlock};
use serde_json::{Map, Value, json};

use crate::backend::Backend;

/// Runs one tool call and returns its result. `auth` is the caller's `Authorization` header
/// value, forwarded to the API; `None` is a backend with its own key.
pub async fn dispatch<B: Backend>(
    backend: &B,
    name: &str,
    arguments: Value,
    auth: Option<&str>,
) -> CallToolResult {
    let args = Arguments(&arguments);
    let result = match name {
        "list_traces" => list_traces(backend, &args, auth).await,
        "get_trace" => get_trace(backend, &args, auth).await,
        "list_sessions" => list_sessions(backend, &args, auth).await,
        "get_session" => get_session(backend, &args, auth).await,
        "list_targets" => list_targets(backend, &args, auth).await,
        "list_suites" => list_suites(backend, &args, auth).await,
        "get_suite_source" => get_suite_source(backend, &args, auth).await,
        "list_runs" => list_runs(backend, &args, auth).await,
        "get_run" => get_run(backend, &args, auth).await,
        "compare_runs" => compare_runs(backend, &args, auth).await,
        "list_run_trials" => list_run_trials(backend, &args, auth).await,
        "list_prompts" => list_prompts(backend, &args, auth).await,
        "get_prompt" => get_prompt(backend, &args, auth).await,
        "list_datasets" => list_datasets(backend, &args, auth).await,
        "get_overview" => production::get_overview(backend, &args, auth).await,
        "list_alerts" => production::list_alerts(backend, &args, auth).await,
        "list_judges" => production::list_judges(backend, &args, auth).await,
        "get_redteam_catalog" => redteam::get_catalog(backend, &args, auth).await,
        "list_redteam_scans" => redteam::list_scans(backend, &args, auth).await,
        "get_redteam_scan" => redteam::get_scan(backend, &args, auth).await,
        "put_suite_source" => put_suite_source(backend, &args, auth).await,
        "start_run" => start_run(backend, &args, auth).await,
        "run_gate" => run_gate(backend, &args, auth).await,
        "cancel_run" => cancel_run(backend, &args, auth).await,
        "trace_to_case" => trace_to_case(backend, &args, auth).await,
        "create_prompt_version" => create_prompt_version(backend, &args, auth).await,
        "set_prompt_label" => set_prompt_label(backend, &args, auth).await,
        "add_dataset_items" => add_dataset_items(backend, &args, auth).await,
        "add_feedback" => production::add_feedback(backend, &args, auth).await,
        "add_scores" => production::add_scores(backend, &args, auth).await,
        "start_redteam_scan" => redteam::start_scan(backend, &args, auth).await,
        "publish_target_version" => targets::publish_version(backend, &args, auth).await,
        "replay_trace" => targets::replay_trace(backend, &args, auth).await,
        "run_playground" => targets::run_playground(backend, &args, auth).await,
        _ => Err(error_result(format!(
            "invalid_request: There is no tool named `{name}`."
        ))),
    };
    match result {
        Ok(body) => success_result(&body),
        Err(result) => result,
    }
}

/// The tool's `arguments` object, read by field name.
struct Arguments<'a>(&'a Value);

impl Arguments<'_> {
    fn get(&self, field: &str) -> Option<&Value> {
        self.0.get(field)
    }

    fn text(&self, field: &str) -> Option<&str> {
        self.0.get(field).and_then(Value::as_str)
    }
}

/// The argument a request cannot be built without, as a tool error when it is missing.
fn need<'a>(
    tool: &'static str,
    args: &'a Arguments<'a>,
    field: &'static str,
) -> Result<&'a Value, CallToolResult> {
    args.get(field).ok_or_else(|| {
        error_result(format!(
            "invalid_request: The tool `{tool}` needs the `{field}` argument."
        ))
    })
}

/// The argument a request path is built from, as a tool error when it is missing.
fn need_text<'a>(
    tool: &'static str,
    args: &'a Arguments<'a>,
    field: &'static str,
) -> Result<&'a str, CallToolResult> {
    need(tool, args, field).and_then(|value| {
        value.as_str().ok_or_else(|| {
            error_result(format!(
                "invalid_request: The tool `{tool}` needs the `{field}` argument as a string."
            ))
        })
    })
}

/// Percent-encodes one path segment or query value. Path separators are not encoded.
fn encode(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    for byte in raw.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char);
            }
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

/// Joins `base` with `key=value` pairs from the fields named, skipping absent ones. Values the
/// API reads as text, numbers or booleans travel as their text; anything else is not a query
/// parameter the API defines and is ignored.
fn query(base: &str, args: &Arguments<'_>, fields: &[&str]) -> String {
    let mut pairs: Vec<String> = Vec::new();
    for field in fields {
        let Some(value) = args.get(field) else {
            continue;
        };
        let text = match value {
            Value::String(text) => text.clone(),
            Value::Number(number) => number.to_string(),
            Value::Bool(flag) => flag.to_string(),
            Value::Null | Value::Array(_) | Value::Object(_) => continue,
        };
        pairs.push(format!("{}={}", encode(field), encode(&text)));
    }
    if pairs.is_empty() {
        base.to_owned()
    } else {
        format!("{base}?{}", pairs.join("&"))
    }
}

/// The project a tool call runs against: an explicit `projectId`, else the key's own project,
/// which an org-level key does not carry.
async fn project_id<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<String, CallToolResult> {
    if let Some(project_id) = args.text("projectId") {
        return Ok(project_id.to_owned());
    }
    let identity = api(backend, "GET", "/v1/identity", auth, None).await?;
    identity
        .get("projectId")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| {
            error_result(
                "invalid_request: This API key is not tied to a project. Pass the `projectId` argument.",
            )
        })
}

/// One API request: a `2xx` body is the value, anything else is a tool error result.
async fn api<B: Backend>(
    backend: &B,
    method: &str,
    path_and_query: &str,
    auth: Option<&str>,
    body: Option<Value>,
) -> Result<Value, CallToolResult> {
    match backend.request(method, path_and_query, auth, body).await {
        Err(error) => {
            tracing::error!(error = %error, "the MCP backend could not reach the API");
            Err(error_result(
                "unavailable: The Hyperion API could not be reached. The server may be down.",
            ))
        }
        Ok((status, body)) if status.is_success() => Ok(body),
        Ok((_, body)) => Err(api_error_result(&body)),
    }
}

/// An API error body as a tool result: the `code`, the `message`, then one line per field error.
fn api_error_result(body: &Value) -> CallToolResult {
    let error = body.get("error");
    let code = error
        .and_then(|error| error.get("code"))
        .and_then(Value::as_str)
        .unwrap_or("internal");
    let message = error
        .and_then(|error| error.get("message"))
        .and_then(Value::as_str)
        .unwrap_or("The Hyperion API returned an error.");
    let mut text = format!("{code}: {message}");
    if let Some(fields) = error
        .and_then(|error| error.get("errors"))
        .and_then(Value::as_array)
    {
        for field_error in fields {
            let field = field_error
                .get("field")
                .and_then(Value::as_str)
                .unwrap_or("");
            let detail = field_error
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("");
            text.push_str(&format!("\n- {field}: {detail}"));
        }
    }
    error_result(text)
}

/// A successful answer as text: YAML is already a string, anything else is compact JSON.
fn success_result(body: &Value) -> CallToolResult {
    let text = match body {
        Value::String(text) => text.clone(),
        _ => body.to_string(),
    };
    CallToolResult::success(vec![ContentBlock::text(text)])
}

fn error_result(text: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(text.into())])
}

/// A suite's id from its key, in one filtered list call. A project suite and an inherited org or
/// platform suite may share a key; then the caller must name the suite by id.
async fn suite_id<B: Backend>(
    backend: &B,
    project_id: &str,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<String, CallToolResult> {
    if let Some(suite_id) = args.text("suiteId") {
        return Ok(suite_id.to_owned());
    }
    let key = need_text("start_run", args, "suiteKey")?;
    let filter = json!({"key": key, "limit": "2"});
    let path = query(
        &format!("/v1/projects/{}/suites", encode(project_id)),
        &Arguments(&filter),
        &["key", "limit"],
    );
    let page = api(backend, "GET", &path, auth, None).await?;
    let matches: Vec<&Value> = page
        .get("data")
        .and_then(Value::as_array)
        .map(|data| data.iter().collect())
        .unwrap_or_default();
    match matches.as_slice() {
        [] => Err(error_result(format!(
            "not_found: No suite has key `{key}`. Use `list_suites` to find one."
        ))),
        [suite] => suite
            .get("id")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .ok_or_else(|| error_result("internal: The suite has no id.")),
        _ => Err(error_result(format!(
            "conflict: More than one suite has key `{key}` (a project suite and an inherited one). \
             Pass `suiteId` instead; `list_suites` shows each suite's id and level."
        ))),
    }
}

/// A target's id from `targetId`, or from `targetKey` with one lookup, for the bodies that take
/// only an id.
async fn target_id<B: Backend>(
    tool: &'static str,
    backend: &B,
    project_id: &str,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<String, CallToolResult> {
    if let Some(target_id) = args.text("targetId") {
        return Ok(target_id.to_owned());
    }
    let key = need_text(tool, args, "targetKey")?;
    let target = api(
        backend,
        "GET",
        &format!(
            "/v1/projects/{}/targets/{}",
            encode(project_id),
            encode(key)
        ),
        auth,
        None,
    )
    .await?;
    target
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| error_result("internal: The target has no id."))
}

/// A prompt's id from its key, for the version and label routes that take the id.
async fn prompt_id<B: Backend>(
    backend: &B,
    project_id: &str,
    key: &str,
    auth: Option<&str>,
) -> Result<String, CallToolResult> {
    let prompt = api(
        backend,
        "GET",
        &format!(
            "/v1/projects/{}/prompts/{}",
            encode(project_id),
            encode(key)
        ),
        auth,
        None,
    )
    .await?;
    // The detail view flattens the prompt, so `id` sits at the top level.
    prompt
        .get("id")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .ok_or_else(|| error_result("internal: The prompt has no id."))
}

/// A body with one key per argument that is present, forwarded as-is to the API.
fn body(args: &Arguments<'_>, fields: &[&str]) -> Value {
    Value::Object(fields_of(args, fields))
}

/// The present arguments among `fields`, for a body the caller adds resolved ids to.
fn fields_of(args: &Arguments<'_>, fields: &[&str]) -> Map<String, Value> {
    let mut object = Map::new();
    for field in fields {
        if let Some(value) = args.get(field) {
            object.insert((*field).to_owned(), value.clone());
        }
    }
    object
}

/// `/v1/projects/{project}` followed by `rest`, with the project id encoded.
fn project_path(project: &str, rest: &str) -> String {
    format!("/v1/projects/{}{rest}", encode(project))
}

async fn list_traces<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &format!("/v1/projects/{}/traces", encode(&project)),
        args,
        &[
            "sessionId",
            "targetKey",
            "status",
            "q",
            "from",
            "to",
            "hasFeedback",
            "limit",
            "cursor",
        ],
    );
    api(backend, "GET", &path, auth, None).await
}

async fn get_trace<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let trace_id = need_text("get_trace", args, "traceId")?;
    api(
        backend,
        "GET",
        &format!(
            "/v1/projects/{}/traces/{}",
            encode(&project),
            encode(trace_id)
        ),
        auth,
        None,
    )
    .await
}

async fn list_sessions<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &format!("/v1/projects/{}/sessions", encode(&project)),
        args,
        &["limit", "cursor"],
    );
    api(backend, "GET", &path, auth, None).await
}

async fn get_session<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let session = need_text("get_session", args, "sessionId")?;
    api(
        backend,
        "GET",
        &format!(
            "/v1/projects/{}/sessions/{}",
            encode(&project),
            encode(session)
        ),
        auth,
        None,
    )
    .await
}

async fn list_targets<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &format!("/v1/projects/{}/targets", encode(&project)),
        args,
        &["limit", "cursor", "includeArchived"],
    );
    api(backend, "GET", &path, auth, None).await
}

async fn list_suites<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &format!("/v1/projects/{}/suites", encode(&project)),
        args,
        &["limit", "cursor", "targetId", "level"],
    );
    api(backend, "GET", &path, auth, None).await
}

async fn get_suite_source<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let suite = need_text("get_suite_source", args, "suiteId")?;
    api(
        backend,
        "GET",
        &format!(
            "/v1/projects/{}/suites/{}/source",
            encode(&project),
            encode(suite)
        ),
        auth,
        None,
    )
    .await
}

async fn list_runs<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &format!("/v1/projects/{}/runs", encode(&project)),
        args,
        &["limit", "cursor", "suiteId", "targetId", "status"],
    );
    api(backend, "GET", &path, auth, None).await
}

async fn get_run<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let run = need_text("get_run", args, "runId")?;
    api(
        backend,
        "GET",
        &format!("/v1/projects/{}/runs/{}", encode(&project), encode(run)),
        auth,
        None,
    )
    .await
}

async fn compare_runs<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let run = need_text("compare_runs", args, "runId")?;
    let path = query(
        &format!(
            "/v1/projects/{}/runs/{}/compare",
            encode(&project),
            encode(run)
        ),
        args,
        &["baseRunId"],
    );
    api(backend, "GET", &path, auth, None).await
}

async fn list_run_trials<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let run = need_text("list_run_trials", args, "runId")?;
    let path = project_path(&project, &format!("/runs/{}/trials", encode(run)));
    api(backend, "GET", &path, auth, None).await
}

async fn cancel_run<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let run = need_text("cancel_run", args, "runId")?;
    let path = project_path(&project, &format!("/runs/{}/cancel", encode(run)));
    api(backend, "POST", &path, auth, None).await
}

async fn list_prompts<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &format!("/v1/projects/{}/prompts", encode(&project)),
        args,
        &["limit", "cursor"],
    );
    api(backend, "GET", &path, auth, None).await
}

async fn get_prompt<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let key = need_text("get_prompt", args, "key")?;
    let path = query(
        &format!("/v1/projects/{}/prompts/{}", encode(&project), encode(key)),
        args,
        &["label", "version"],
    );
    api(backend, "GET", &path, auth, None).await
}

async fn list_datasets<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let path = query(
        &format!("/v1/projects/{}/datasets", encode(&project)),
        args,
        &["limit", "cursor"],
    );
    api(backend, "GET", &path, auth, None).await
}

async fn put_suite_source<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let key = need_text("put_suite_source", args, "key")?;
    let yaml = need_text("put_suite_source", args, "yaml")?;
    let path = query(
        &format!(
            "/v1/projects/{}/suites/by-key/{}/source",
            encode(&project),
            encode(key)
        ),
        args,
        &["level", "targetKey", "parentKey", "source"],
    );
    api(
        backend,
        "PUT",
        &path,
        auth,
        Some(Value::String(yaml.to_owned())),
    )
    .await
}

async fn start_run<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let suite = suite_id(backend, &project, args, auth).await?;
    let target = target_id("start_run", backend, &project, args, auth).await?;
    let mut object = body(
        args,
        &[
            "targetVersionId",
            "trials",
            "budgetMicroUsd",
            "isDryRun",
            "trigger",
        ],
    )
    .as_object()
    .cloned()
    .unwrap_or_default();
    object.insert("suiteId".to_owned(), Value::String(suite));
    object.insert("targetId".to_owned(), Value::String(target));
    api(
        backend,
        "POST",
        &format!("/v1/projects/{}/runs", encode(&project)),
        auth,
        Some(Value::Object(object)),
    )
    .await
}

async fn run_gate<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let run = need_text("run_gate", args, "runId")?;
    let mut object = body(args, &["waitSeconds", "gate"])
        .as_object()
        .cloned()
        .unwrap_or_default();
    object.insert("runId".to_owned(), Value::String(run.to_owned()));
    api(
        backend,
        "POST",
        &format!("/v1/projects/{}/gate", encode(&project)),
        auth,
        Some(Value::Object(object)),
    )
    .await
}

async fn trace_to_case<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let trace_id = need_text("trace_to_case", args, "traceId")?;
    let suite = need_text("trace_to_case", args, "suiteId")?;
    let mut object = body(args, &["key", "assert"])
        .as_object()
        .cloned()
        .unwrap_or_default();
    object.insert("suiteId".to_owned(), Value::String(suite.to_owned()));
    api(
        backend,
        "POST",
        &format!(
            "/v1/projects/{}/traces/{}/cases",
            encode(&project),
            encode(trace_id)
        ),
        auth,
        Some(Value::Object(object)),
    )
    .await
}

async fn create_prompt_version<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let key = need_text("create_prompt_version", args, "promptKey")?;
    let prompt = prompt_id(backend, &project, key, auth).await?;
    let template = need("create_prompt_version", args, "template")?;
    let mut object = body(args, &["model", "params", "note"])
        .as_object()
        .cloned()
        .unwrap_or_default();
    object.insert("template".to_owned(), template.clone());
    api(
        backend,
        "POST",
        &format!(
            "/v1/projects/{}/prompts/{}/versions",
            encode(&project),
            encode(&prompt)
        ),
        auth,
        Some(Value::Object(object)),
    )
    .await
}

async fn set_prompt_label<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let key = need_text("set_prompt_label", args, "promptKey")?;
    let prompt = prompt_id(backend, &project, key, auth).await?;
    let label = need_text("set_prompt_label", args, "label")?;
    let version = need("set_prompt_label", args, "version")?;
    api(
        backend,
        "PUT",
        &format!(
            "/v1/projects/{}/prompts/{}/labels/{}",
            encode(&project),
            encode(&prompt),
            encode(label)
        ),
        auth,
        Some(json!({"version": version.clone()})),
    )
    .await
}

async fn add_dataset_items<B: Backend>(
    backend: &B,
    args: &Arguments<'_>,
    auth: Option<&str>,
) -> Result<Value, CallToolResult> {
    let project = project_id(backend, args, auth).await?;
    let dataset = need_text("add_dataset_items", args, "datasetId")?;
    let items = need("add_dataset_items", args, "items")?;
    api(
        backend,
        "POST",
        &format!(
            "/v1/projects/{}/datasets/{}/items",
            encode(&project),
            encode(dataset)
        ),
        auth,
        Some(json!({"items": items.clone()})),
    )
    .await
}

#[cfg(test)]
#[allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
mod tests {
    use axum::http::StatusCode;
    use serde_json::json;

    use super::test_backend::{Fake, PROJECT, Reply, is_error, text};
    use super::*;

    /// Every tool, with the request it must make once the project is given. The third column is
    /// the arguments the call takes; resolution-free tools are the ones that only need ids.
    #[tokio::test]
    async fn every_tool_maps_to_its_api_request() {
        let cases: Vec<(&str, Value, &str, String)> = vec![
            (
                "list_traces",
                json!({"projectId": PROJECT, "status": "ok", "q": "refund", "limit": 5}),
                "GET",
                format!("/v1/projects/{PROJECT}/traces?status=ok&q=refund&limit=5"),
            ),
            (
                "get_trace",
                json!({"projectId": PROJECT, "traceId": "trace-1"}),
                "GET",
                format!("/v1/projects/{PROJECT}/traces/trace-1"),
            ),
            (
                "list_sessions",
                json!({"projectId": PROJECT}),
                "GET",
                format!("/v1/projects/{PROJECT}/sessions"),
            ),
            (
                "get_session",
                json!({"projectId": PROJECT, "sessionId": "session-1"}),
                "GET",
                format!("/v1/projects/{PROJECT}/sessions/session-1"),
            ),
            (
                "list_targets",
                json!({"projectId": PROJECT}),
                "GET",
                format!("/v1/projects/{PROJECT}/targets"),
            ),
            (
                "list_suites",
                json!({"projectId": PROJECT, "level": "agent"}),
                "GET",
                format!("/v1/projects/{PROJECT}/suites?level=agent"),
            ),
            (
                "get_suite_source",
                json!({"projectId": PROJECT, "suiteId": "suite-1"}),
                "GET",
                format!("/v1/projects/{PROJECT}/suites/suite-1/source"),
            ),
            (
                "list_runs",
                json!({"projectId": PROJECT, "status": "succeeded"}),
                "GET",
                format!("/v1/projects/{PROJECT}/runs?status=succeeded"),
            ),
            (
                "get_run",
                json!({"projectId": PROJECT, "runId": "run-1"}),
                "GET",
                format!("/v1/projects/{PROJECT}/runs/run-1"),
            ),
            (
                "compare_runs",
                json!({"projectId": PROJECT, "runId": "run-2"}),
                "GET",
                format!("/v1/projects/{PROJECT}/runs/run-2/compare"),
            ),
            (
                "list_run_trials",
                json!({"projectId": PROJECT, "runId": "run-2"}),
                "GET",
                format!("/v1/projects/{PROJECT}/runs/run-2/trials"),
            ),
            (
                "cancel_run",
                json!({"projectId": PROJECT, "runId": "run-2"}),
                "POST",
                format!("/v1/projects/{PROJECT}/runs/run-2/cancel"),
            ),
            (
                "list_prompts",
                json!({"projectId": PROJECT}),
                "GET",
                format!("/v1/projects/{PROJECT}/prompts"),
            ),
            (
                "get_prompt",
                json!({"projectId": PROJECT, "key": "support-bot", "label": "production"}),
                "GET",
                format!("/v1/projects/{PROJECT}/prompts/support-bot?label=production"),
            ),
            (
                "list_datasets",
                json!({"projectId": PROJECT}),
                "GET",
                format!("/v1/projects/{PROJECT}/datasets"),
            ),
            (
                "run_gate",
                json!({"projectId": PROJECT, "runId": "run-1", "waitSeconds": 5}),
                "POST",
                format!("/v1/projects/{PROJECT}/gate"),
            ),
            (
                "trace_to_case",
                json!({"projectId": PROJECT, "traceId": "trace-1", "suiteId": "suite-1"}),
                "POST",
                format!("/v1/projects/{PROJECT}/traces/trace-1/cases"),
            ),
            (
                "add_dataset_items",
                json!({"projectId": PROJECT, "datasetId": "ds-1", "items": [{"input": "hi"}]}),
                "POST",
                format!("/v1/projects/{PROJECT}/datasets/ds-1/items"),
            ),
        ];
        for (name, arguments, method, path) in &cases {
            let fake = Fake::default();
            let result = dispatch(&fake, name, arguments.clone(), Some("Bearer hyp_sk_x")).await;
            assert!(
                !is_error(&result),
                "{name} should succeed: {}",
                text(&result)
            );
            let calls = fake.calls();
            assert_eq!(calls.len(), 1, "tool {name} must make one request");
            assert_eq!(calls[0].0, *method, "tool {name} method");
            assert_eq!(calls[0].1, *path, "tool {name} path");
        }
    }

    #[tokio::test]
    async fn write_tools_built_bodies_and_raw_yaml() {
        let fake = Fake::default();
        let yaml = "version: 1\nkey: support-bot\nname: Support bot\ncases: []\n";
        let result = dispatch(
            &fake,
            "put_suite_source",
            json!({"projectId": PROJECT, "key": "support-bot", "yaml": yaml, "level": "agent", "targetKey": "bot"}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "PUT");
        assert_eq!(
            calls[0].1,
            format!(
                "/v1/projects/{PROJECT}/suites/by-key/support-bot/source?level=agent&targetKey=bot"
            )
        );
        assert_eq!(calls[0].2, Some(Value::String(yaml.to_owned())));

        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "start_run",
            json!({"projectId": PROJECT, "suiteId": "suite-1", "targetId": "target-1", "trials": 3, "budgetMicroUsd": 500}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls.len(), 1);
        assert_eq!(calls[0].0, "POST");
        assert_eq!(
            calls[0].2,
            Some(
                json!({"suiteId": "suite-1", "targetId": "target-1", "trials": 3, "budgetMicroUsd": 500})
            )
        );

        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "run_gate",
            json!({"projectId": PROJECT, "runId": "run-1", "waitSeconds": 5, "gate": {"minPassRate": 0.9}}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(
            calls[0].2,
            Some(json!({"runId": "run-1", "waitSeconds": 5, "gate": {"minPassRate": 0.9}}))
        );

        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "trace_to_case",
            json!({"projectId": PROJECT, "traceId": "trace-1", "suiteId": "suite-1", "key": "refund", "assert": [{"type": "contains", "value": "refund"}]}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(
            calls[0].2,
            Some(
                json!({"suiteId": "suite-1", "key": "refund", "assert": [{"type": "contains", "value": "refund"}]})
            )
        );

        let fake = Fake::default();
        let result = dispatch(
            &fake,
            "add_dataset_items",
            json!({"projectId": PROJECT, "datasetId": "ds-1", "items": [{"input": "hi", "expected": "hello"}]}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(
            calls[0].2,
            Some(json!({"items": [{"input": "hi", "expected": "hello"}]}))
        );

        let fake = Fake::with(vec![
            Reply::Ok(
                StatusCode::OK,
                json!({"id": "prompt-1", "key": "support-bot", "versions": []}),
            ),
            Reply::Ok(StatusCode::OK, json!({"label": "production", "version": 3})),
        ]);
        let result = dispatch(
            &fake,
            "set_prompt_label",
            json!({"projectId": PROJECT, "promptKey": "support-bot", "label": "production", "version": 3}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(
            calls[1].1,
            format!("/v1/projects/{PROJECT}/prompts/prompt-1/labels/production")
        );
        assert_eq!(calls[1].2, Some(json!({"version": 3})));
    }

    #[tokio::test]
    async fn yaml_result_comes_back_as_text() {
        let fake = Fake::with(vec![Reply::Ok(
            StatusCode::OK,
            Value::String("version: 1\nkey: support-bot\n".to_owned()),
        )]);
        let result = dispatch(
            &fake,
            "get_suite_source",
            json!({"projectId": PROJECT, "suiteId": "suite-1"}),
            None,
        )
        .await;
        assert!(!is_error(&result));
        assert!(text(&result).contains("version: 1"), "{}", text(&result));
    }

    #[tokio::test]
    async fn api_errors_become_tool_errors() {
        // 404: the resource does not exist.
        let fake = Fake::with(vec![Reply::Ok(
            StatusCode::NOT_FOUND,
            json!({"error": {"code": "not_found", "message": "There is nothing here.", "requestId": "r-1"}}),
        )]);
        let result = dispatch(
            &fake,
            "get_trace",
            json!({"projectId": PROJECT, "traceId": "nope"}),
            None,
        )
        .await;
        assert!(is_error(&result));
        assert!(text(&result).contains("not_found"), "{}", text(&result));

        // 403: the key lacks the scope.
        let fake = Fake::with(vec![Reply::Ok(
            StatusCode::FORBIDDEN,
            json!({"error": {"code": "permission_denied", "message": "You do not have the role or scope this endpoint needs.", "requestId": "r-2"}}),
        )]);
        let result = dispatch(
            &fake,
            "put_suite_source",
            json!({"projectId": PROJECT, "key": "support-bot", "yaml": "version: 1\n"}),
            None,
        )
        .await;
        assert!(is_error(&result));
        assert!(
            text(&result).contains("permission_denied"),
            "{}",
            text(&result)
        );

        // 400 with field errors: every field is named.
        let fake = Fake::with(vec![Reply::Ok(
            StatusCode::BAD_REQUEST,
            json!({"error": {"code": "invalid_request", "message": "The request is not valid.", "requestId": "r-3", "errors": [{"field": "/key", "code": "invalid_format", "message": "Use lower-case letters, digits and single dashes."}]}}),
        )]);
        let result = dispatch(
            &fake,
            "put_suite_source",
            json!({"projectId": PROJECT, "key": "Bad Key", "yaml": "version: 1\n"}),
            None,
        )
        .await;
        assert!(is_error(&result));
        assert!(
            text(&result).contains("invalid_request"),
            "{}",
            text(&result)
        );
        assert!(text(&result).contains("/key"), "{}", text(&result));

        // A backend that cannot reach the API at all.
        let fake = Fake::with(vec![Reply::Fail("connection refused".to_owned())]);
        let result = dispatch(&fake, "list_traces", json!({"projectId": PROJECT}), None).await;
        assert!(is_error(&result));
        assert!(text(&result).contains("unavailable"), "{}", text(&result));
        assert!(
            !text(&result).contains("refused"),
            "the log's detail must stay out: {}",
            text(&result)
        );
    }

    #[tokio::test]
    async fn project_comes_from_the_key_when_omitted() {
        let fake = Fake::with(vec![
            Reply::Ok(
                StatusCode::OK,
                json!({"orgId": "org-1", "projectId": PROJECT, "scopes": ["read"]}),
            ),
            Reply::Ok(StatusCode::OK, json!({"data": [], "nextCursor": null})),
        ]);
        let result = dispatch(&fake, "list_traces", json!({}), Some("Bearer hyp_sk_x")).await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls.len(), 2, "identity first, then the tool call");
        assert_eq!(calls[0].1, "/v1/identity");
        assert_eq!(calls[1].1, format!("/v1/projects/{PROJECT}/traces"));

        // An org-level key carries no project: the tool must say so.
        let fake = Fake::with(vec![Reply::Ok(
            StatusCode::OK,
            json!({"orgId": "org-1", "projectId": null, "scopes": ["read"]}),
        )]);
        let result = dispatch(&fake, "list_traces", json!({}), Some("Bearer hyp_sk_x")).await;
        assert!(is_error(&result));
        assert!(text(&result).contains("projectId"), "{}", text(&result));
        assert_eq!(fake.calls().len(), 1, "no tool request without a project");

        // A key the API rejects is forwarded as the tool error.
        let fake = Fake::with(vec![Reply::Ok(
            StatusCode::UNAUTHORIZED,
            json!({"error": {"code": "unauthenticated", "message": "The credentials are not valid.", "requestId": "r-4"}}),
        )]);
        let result = dispatch(&fake, "list_traces", json!({}), Some("Bearer hyp_sk_bad")).await;
        assert!(is_error(&result));
        assert!(
            text(&result).contains("unauthenticated"),
            "{}",
            text(&result)
        );
    }

    #[tokio::test]
    async fn ids_and_keys_resolve_before_the_write() {
        // A target key resolves with one lookup; the run carries the id.
        let fake = Fake::with(vec![
            Reply::Ok(StatusCode::OK, json!({"id": "target-1", "key": "bot"})),
            Reply::Ok(StatusCode::CREATED, json!({"id": "run-1"})),
        ]);
        let result = dispatch(
            &fake,
            "start_run",
            json!({"projectId": PROJECT, "suiteId": "suite-1", "targetKey": "bot"}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(calls.len(), 2);
        assert_eq!(calls[0].1, format!("/v1/projects/{PROJECT}/targets/bot"));
        assert_eq!(
            calls[1].2,
            Some(json!({"suiteId": "suite-1", "targetId": "target-1"}))
        );

        // A suite key resolves with one filtered list call.
        let fake = Fake::with(vec![
            Reply::Ok(
                StatusCode::OK,
                json!({"data": [{"id": "suite-9", "key": "support-bot"}], "nextCursor": null}),
            ),
            Reply::Ok(StatusCode::OK, json!({"id": "target-1"})),
            Reply::Ok(StatusCode::CREATED, json!({"id": "run-1"})),
        ]);
        let result = dispatch(
            &fake,
            "start_run",
            json!({"projectId": PROJECT, "suiteKey": "support-bot", "targetId": "target-1"}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(
            calls[0].1,
            format!("/v1/projects/{PROJECT}/suites?key=support-bot&limit=2")
        );
        assert_eq!(
            calls[1].2,
            Some(json!({"suiteId": "suite-9", "targetId": "target-1"}))
        );

        // An unknown suite key is a tool error naming `list_suites`.
        let fake = Fake::with(vec![Reply::Ok(
            StatusCode::OK,
            json!({"data": [], "nextCursor": null}),
        )]);
        let result = dispatch(
            &fake,
            "start_run",
            json!({"projectId": PROJECT, "suiteKey": "nope", "targetId": "target-1"}),
            None,
        )
        .await;
        assert!(is_error(&result));
        assert!(text(&result).contains("not_found"), "{}", text(&result));
        assert_eq!(fake.calls().len(), 1, "no run starts without a suite");

        // A key shared by a project suite and an inherited one asks for the id.
        let fake = Fake::with(vec![Reply::Ok(
            StatusCode::OK,
            json!({"data": [{"id": "suite-1", "key": "base"}, {"id": "suite-2", "key": "base"}],
                   "nextCursor": null}),
        )]);
        let result = dispatch(
            &fake,
            "start_run",
            json!({"projectId": PROJECT, "suiteKey": "base", "targetId": "target-1"}),
            None,
        )
        .await;
        assert!(is_error(&result));
        assert!(text(&result).contains("suiteId"), "{}", text(&result));
        assert_eq!(
            fake.calls().len(),
            1,
            "no run starts with an ambiguous suite"
        );

        // A prompt key resolves to the id for the version route.
        let fake = Fake::with(vec![
            Reply::Ok(
                StatusCode::OK,
                json!({"id": "prompt-1", "key": "support-bot", "versions": []}),
            ),
            Reply::Ok(StatusCode::CREATED, json!({"id": "v-2", "version": 2})),
        ]);
        let result = dispatch(
            &fake,
            "create_prompt_version",
            json!({"projectId": PROJECT, "promptKey": "support-bot", "template": "Hi"}),
            None,
        )
        .await;
        assert!(!is_error(&result), "{}", text(&result));
        let calls = fake.calls();
        assert_eq!(
            calls[0].1,
            format!("/v1/projects/{PROJECT}/prompts/support-bot")
        );
        assert_eq!(
            calls[1].1,
            format!("/v1/projects/{PROJECT}/prompts/prompt-1/versions")
        );
        assert_eq!(calls[1].2, Some(json!({"template": "Hi"})));
    }

    #[tokio::test]
    async fn missing_arguments_and_unknown_tools_are_tool_errors() {
        let fake = Fake::default();
        let result = dispatch(&fake, "get_trace", json!({"projectId": PROJECT}), None).await;
        assert!(is_error(&result));
        assert!(
            text(&result).contains("needs the `traceId`"),
            "{}",
            text(&result)
        );
        assert!(fake.calls().is_empty(), "no request without a trace id");

        let fake = Fake::default();
        let result = dispatch(&fake, "nope", json!({"projectId": PROJECT}), None).await;
        assert!(is_error(&result));
        assert!(text(&result).contains("no tool named"), "{}", text(&result));
        assert!(fake.calls().is_empty());
    }
}

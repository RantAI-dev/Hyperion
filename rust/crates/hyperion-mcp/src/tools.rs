//! The tools, as an agent reads them: name, description, annotations and input schema.
//! `call::dispatch` maps each name to one API request, so the schema is the contract a client
//! validates against; the API still validates every value it receives. The core loop (traces,
//! suites, runs, prompts, datasets) is here; other areas are in the submodules.

mod production;
mod redteam;
mod targets;

use std::sync::Arc;

use rmcp::model::{JsonObject, Tool, ToolAnnotations};
use serde_json::{Map, Value, json};

/// The project id every tool accepts, and why an org-level key must name one.
fn project() -> (&'static str, Value) {
    (
        "projectId",
        string(
            "The project id. Omit this for a project-scoped API key; an org-level key must name the project.",
        ),
    )
}

/// A page size with the paging rule, which is the same on every list tool.
fn limit() -> (&'static str, Value) {
    (
        "limit",
        integer(
            "Page size for one response. Lists are paginated: pass `limit` and the `nextCursor` from a previous response to read the next page. Do not fetch every page unless asked.",
        ),
    )
}

/// The opaque cursor a previous response carried.
fn cursor() -> (&'static str, Value) {
    (
        "cursor",
        string(
            "The `nextCursor` from a previous response of this tool. Omit it for the first page.",
        ),
    )
}

fn string(description: &'static str) -> Value {
    json!({"type": "string", "description": description})
}

fn string_enum(description: &'static str, values: &[&str]) -> Value {
    json!({"type": "string", "description": description, "enum": values})
}

fn integer(description: &'static str) -> Value {
    json!({"type": "integer", "description": description})
}

fn boolean(description: &'static str) -> Value {
    json!({"type": "boolean", "description": description})
}

fn any(description: &'static str) -> Value {
    json!({"description": description})
}

fn array(description: &'static str) -> Value {
    json!({"type": "array", "description": description})
}

/// An array whose items the client can check before the call.
fn array_of(description: &'static str, items: Value) -> Value {
    json!({"type": "array", "description": description, "items": items})
}

/// Strings from a fixed vocabulary that a catalog tool lists.
fn strings(description: &'static str) -> Value {
    array_of(description, json!({"type": "string"}))
}

/// An object schema from its properties and required fields; unknown fields are refused.
fn input_schema(
    properties: &[(&'static str, Value)],
    required: &[&'static str],
) -> Arc<JsonObject> {
    let mut object = Map::new();
    object.insert("type".to_owned(), Value::String("object".to_owned()));
    object.insert("additionalProperties".to_owned(), Value::Bool(false));
    let mut map = Map::new();
    for (name, schema) in properties {
        map.insert((*name).to_owned(), schema.clone());
    }
    object.insert("properties".to_owned(), Value::Object(map));
    if !required.is_empty() {
        object.insert(
            "required".to_owned(),
            Value::Array(
                required
                    .iter()
                    .map(|name| Value::String((*name).to_owned()))
                    .collect(),
            ),
        );
    }
    Arc::new(object)
}

fn read(
    name: &'static str,
    title: &'static str,
    description: &'static str,
    properties: &[(&'static str, Value)],
    required: &[&'static str],
) -> Tool {
    Tool::new(name, description, input_schema(properties, required))
        .with_title(title)
        .with_annotations(
            ToolAnnotations::new()
                .read_only(true)
                .idempotent(true)
                .open_world(false),
        )
}

fn write(
    name: &'static str,
    title: &'static str,
    description: &'static str,
    properties: &[(&'static str, Value)],
    required: &[&'static str],
    idempotent: bool,
) -> Tool {
    Tool::new(name, description, input_schema(properties, required))
        .with_title(title)
        .with_annotations(
            ToolAnnotations::new()
                .read_only(false)
                .destructive(false)
                .idempotent(idempotent)
                .open_world(false),
        )
}

/// A write that calls the agent under test or a model: it reaches outside Hyperion, and it can
/// spend the project's money.
fn calls_out(mut tool: Tool) -> Tool {
    if let Some(annotations) = tool.annotations.as_mut() {
        annotations.open_world_hint = Some(true);
    }
    tool
}

/// A write whose effect cannot be taken back, such as stopping a run.
fn destructive(mut tool: Tool) -> Tool {
    if let Some(annotations) = tool.annotations.as_mut() {
        annotations.destructive_hint = Some(true);
    }
    tool
}

/// The tools in the order `list_tools` advertises them: reads first, then writes.
#[must_use]
pub fn tools() -> Vec<Tool> {
    let mut all = core_reads();
    all.extend(production::reads());
    all.extend(redteam::reads());
    all.extend(core_writes());
    all.extend(production::writes());
    all.extend(redteam::writes());
    all.extend(targets::writes());
    all
}

fn core_reads() -> Vec<Tool> {
    vec![
        read(
            "list_traces",
            "List traces",
            "List the traces in a project, newest first. Use it to find a trace by filter or free text before `get_trace`. Lists are paginated with `cursor` and `limit`; pass `cursor` from `nextCursor` for the next page and do not fetch every page unless asked.",
            &[
                project(),
                ("sessionId", string("Only traces of this session.")),
                ("targetKey", string("Only traces of this target key.")),
                (
                    "status",
                    string_enum("Overall status of the trace.", &["ok", "error"]),
                ),
                (
                    "q",
                    string("Free-text search over the trace's name, input and output."),
                ),
                (
                    "from",
                    string("Only traces started at or after this instant (RFC 3339, UTC)."),
                ),
                (
                    "to",
                    string("Only traces started before this instant (RFC 3339, UTC)."),
                ),
                (
                    "hasFeedback",
                    boolean("Only traces that have feedback, true or false."),
                ),
                limit(),
                cursor(),
            ],
            &[],
        ),
        read(
            "get_trace",
            "Get a trace",
            "Get one trace with its spans, scores and feedback, by row id or W3C trace id (32 hex characters).",
            &[
                project(),
                ("traceId", string("The trace id or W3C trace id.")),
            ],
            &["traceId"],
        ),
        read(
            "list_sessions",
            "List sessions",
            "List the conversation sessions in a project, newest first, each with its trace count and last activity. Paginated with `cursor` and `limit`; see `list_traces`.",
            &[project(), limit(), cursor()],
            &[],
        ),
        read(
            "get_session",
            "Get a session",
            "Get every trace of one session, oldest first.",
            &[
                project(),
                (
                    "sessionId",
                    string("The session id, as `list_sessions` returned it."),
                ),
            ],
            &["sessionId"],
        ),
        read(
            "list_targets",
            "List targets",
            "List the agent targets in a project, each with its latest version. Paginated with `cursor` and `limit`; see `list_traces`.",
            &[
                project(),
                (
                    "includeArchived",
                    boolean("Include archived targets, true or false."),
                ),
                limit(),
                cursor(),
            ],
            &[],
        ),
        read(
            "list_suites",
            "List suites",
            "List the eval suites in a project, including inherited org and platform suites, each with its case count. Paginated with `cursor` and `limit`; see `list_traces`.",
            &[
                project(),
                ("targetId", string("Only suites of this target.")),
                (
                    "level",
                    string_enum("Only suites of this level.", &["org", "agent", "platform"]),
                ),
                limit(),
                cursor(),
            ],
            &[],
        ),
        read(
            "get_suite_source",
            "Get suite source",
            "Get one suite's YAML source, the suite file that defines it. Use `list_suites` to find the suite id. Ask for this before editing a suite with `put_suite_source`.",
            &[
                project(),
                (
                    "suiteId",
                    string("The suite id, as `list_suites` returned it."),
                ),
            ],
            &["suiteId"],
        ),
        read(
            "list_runs",
            "List runs",
            "List the eval runs in a project, newest first, each with its status, summary and gate result. Paginated with `cursor` and `limit`; see `list_traces`.",
            &[
                project(),
                ("suiteId", string("Only runs of this suite.")),
                ("targetId", string("Only runs of this target.")),
                (
                    "status",
                    string_enum(
                        "Only runs in this state.",
                        &["queued", "running", "succeeded", "failed", "cancelled"],
                    ),
                ),
                limit(),
                cursor(),
            ],
            &[],
        ),
        read(
            "get_run",
            "Get a run",
            "Get one run: its status, pass-rate summary, cost, gate result and comparison, where present. A run is finished when `status` is `succeeded`, `failed` or `cancelled`; a running run has no summary yet, so poll this tool after `start_run`.",
            &[
                project(),
                (
                    "runId",
                    string("The run id, as `list_runs` or `start_run` returned it."),
                ),
            ],
            &["runId"],
        ),
        read(
            "compare_runs",
            "Compare runs",
            "Compare a run with its baseline run, or with `baseRunId` when given: the pass-rate delta and the per-case regressions between the two. A run that is still queued or running is the error `run_not_finished` (call again later); a run that failed or was cancelled has no summary, so `comparison` is null and `reason` says which side and why.",
            &[
                project(),
                ("runId", string("The head run to compare.")),
                (
                    "baseRunId",
                    string("The baseline run. Omit it to use the run's own baseline."),
                ),
            ],
            &["runId"],
        ),
        read(
            "list_run_trials",
            "List run trials",
            "List every trial of one run: the case key, the target's output, pass or fail, the error, latency, cost, the trace id and each score with its reason. Use it to see why cases failed after `get_run` shows a low pass rate.",
            &[
                project(),
                (
                    "runId",
                    string("The run id, as `list_runs` or `start_run` returned it."),
                ),
            ],
            &["runId"],
        ),
        read(
            "list_prompts",
            "List prompts",
            "List the prompt library, each prompt with its key, latest version number and labels. Paginated with `cursor` and `limit`; see `list_traces`.",
            &[project(), limit(), cursor()],
            &[],
        ),
        read(
            "get_prompt",
            "Get a prompt",
            "Get a prompt by key, with its versions: the latest, or the one `label` (for example `production`), or the one `version` carries. Pass exactly one of `label` and `version`.",
            &[
                project(),
                (
                    "key",
                    string("The prompt key, as `list_prompts` returned it."),
                ),
                ("label", string("A label such as `production`, or omit it.")),
                ("version", integer("A version number, or omit it.")),
            ],
            &["key"],
        ),
        read(
            "list_datasets",
            "List datasets",
            "List the datasets in a project. A dataset is a versioned set of inputs and expectations that suites can run against. Paginated with `cursor` and `limit`; see `list_traces`.",
            &[project(), limit(), cursor()],
            &[],
        ),
    ]
}

fn core_writes() -> Vec<Tool> {
    vec![
        write(
            "put_suite_source",
            "Write suite source",
            "Write a suite's YAML source by suite key, creating or updating the suite. Returns `{suite, isChanged}`; `isChanged` is false when the source is unchanged, so it is safe to repeat. Needs an API key with the `write` scope. An agent suite also names `targetKey`; `level` defaults to `org`, or `agent` when `targetKey` is given.",
            &[
                project(),
                (
                    "key",
                    string("The suite key, in lower-case letters, digits and single dashes."),
                ),
                (
                    "yaml",
                    string(
                        "The suite's YAML source (a SuiteSpec). Its `key:` field must equal `key`.",
                    ),
                ),
                (
                    "level",
                    string_enum("The suite's level.", &["org", "agent"]),
                ),
                (
                    "targetKey",
                    string("For an agent suite, the owning target's key."),
                ),
                (
                    "parentKey",
                    string("For a child suite, the parent suite's key."),
                ),
                (
                    "source",
                    string_enum("Which side owns the suite afterwards.", &["code", "ui"]),
                ),
            ],
            &["key", "yaml"],
            true,
        ),
        write(
            "start_run",
            "Start a run",
            "Start an eval run of a suite against a target version, by suite id or key and target id or key; the id wins when both are given. Returns the run; the worker executes it asynchronously, so poll `get_run` until `status` is `succeeded`, `failed` or `cancelled`. Needs an API key with the `write` scope. Each call starts a new run, so it is not idempotent.",
            &[
                project(),
                (
                    "suiteId",
                    string("The suite id. Omit it when `suiteKey` is given."),
                ),
                (
                    "suiteKey",
                    string("The suite key. Omit it when `suiteId` is given."),
                ),
                (
                    "targetId",
                    string("The target id. Omit it when `targetKey` is given."),
                ),
                (
                    "targetVersionId",
                    string("The target version to pin, or omit it for the latest version."),
                ),
                (
                    "targetKey",
                    string("The target key. Omit it when `targetId` is given."),
                ),
                (
                    "trials",
                    integer("Trials per case, 1 to 100. Omit it for the suite's default."),
                ),
                (
                    "budgetMicroUsd",
                    integer("Spend cap for the run, in micro-USD. Omit it for no cap."),
                ),
                (
                    "isDryRun",
                    boolean(
                        "Score without calling the target, true or false. Omit it for a real run.",
                    ),
                ),
                (
                    "trigger",
                    string_enum("Who asked for the run.", &["api", "ci"]),
                ),
            ],
            &[],
            false,
        ),
        write(
            "run_gate",
            "Run the gate",
            "Evaluate the CI gate for a finished run: does it pass its suite's thresholds? Returns `{isPassed, reasons, runId, comparison}`. Pass `waitSeconds` (at most 25) to wait for a run that is still going; without it a run that has not finished is an error. Pass a `gate` object to override the suite's thresholds. Needs an API key with the `write` scope.",
            &[
                project(),
                ("runId", string("The run to gate.")),
                (
                    "waitSeconds",
                    integer("Wait up to this many seconds for the run to finish, at most 25."),
                ),
                (
                    "gate",
                    any(
                        "A gate override: `minPassRate`, `maxRegressions`, `requireRequiredCases`, `maxCostMicroUsd`, `maxLatencyP95Ms`, `minMetrics`. Omit it to use the suite's gate.",
                    ),
                ),
            ],
            &["runId"],
            true,
        ),
        destructive(write(
            "cancel_run",
            "Cancel a run",
            "Stop a run that is queued or running; its unfinished trials are dropped. A run that has already finished is the error `run_not_cancellable`. Returns the cancelled run. Needs an API key with the `write` scope.",
            &[project(), ("runId", string("The run to cancel."))],
            &["runId"],
            false,
        )),
        write(
            "trace_to_case",
            "Trace to case",
            "Turn a trace into a case in a suite, keeping the trace's input and output. The case key is derived from the trace's name unless `key` is given. Returns the created case. Needs an API key with the `write` scope. Each call creates a new case, so it is not idempotent.",
            &[
                project(),
                ("traceId", string("The trace to turn into a case.")),
                ("suiteId", string("The suite to put the case in.")),
                (
                    "key",
                    string(
                        "The case key, in lower-case letters, digits and single dashes. Omit it to derive one from the trace's name.",
                    ),
                ),
                (
                    "assert",
                    any(
                        "Assertions to add, as in the suite format: one assertion object, or an array of them. Omit it for none.",
                    ),
                ),
            ],
            &["traceId", "suiteId"],
            false,
        ),
        write(
            "create_prompt_version",
            "Create prompt version",
            "Add a new version to an existing prompt, by prompt key. Returns the new version. Needs an API key with the `write` scope. Each call adds a version, so it is not idempotent.",
            &[
                project(),
                (
                    "promptKey",
                    string("The prompt key, as `list_prompts` returned it."),
                ),
                (
                    "template",
                    any(
                        "The prompt template: a string, or an array of chat messages (OpenAI objects with `role` and `content`).",
                    ),
                ),
                (
                    "model",
                    string("The model this version targets, or omit it."),
                ),
                (
                    "params",
                    any("The version's other settings, as a JSON object. Omit it for none."),
                ),
                ("note", string("A note on what changed. Omit it for none.")),
            ],
            &["promptKey", "template"],
            false,
        ),
        write(
            "set_prompt_label",
            "Set prompt label",
            "Move a label, such as `production`, to another version of a prompt, by prompt key and version number. Returns `{label, version}`. Safe to repeat. Needs an API key with the `write` scope.",
            &[
                project(),
                (
                    "promptKey",
                    string("The prompt key, as `list_prompts` returned it."),
                ),
                ("label", string("The label to move.")),
                (
                    "version",
                    integer("The version number the label should point at."),
                ),
            ],
            &["promptKey", "label", "version"],
            true,
        ),
        write(
            "add_dataset_items",
            "Add dataset items",
            "Append items to a dataset. Each item is `{input, expected?, context?, metadata?, sourceTraceId?}`. At most 1000 items per call. Returns the created items. Needs an API key with the `write` scope. Each call appends again, so it is not idempotent.",
            &[
                project(),
                (
                    "datasetId",
                    string("The dataset id, as `list_datasets` returned it."),
                ),
                (
                    "items",
                    array(
                        "One or more items to append; each has an `input` and optional `expected`, `context`, `metadata` and `sourceTraceId`.",
                    ),
                ),
            ],
            &["datasetId", "items"],
            false,
        ),
    ]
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
    use std::collections::BTreeSet;

    use crate::tools::tools;

    #[test]
    fn tool_names_are_unique() {
        let names: BTreeSet<_> = tools().iter().map(|tool| tool.name.clone()).collect();
        assert_eq!(names.len(), tools().len(), "tool names must be unique");
        assert_eq!(tools().len(), 34, "docs/mcp.md names thirty-four tools");
    }

    #[test]
    fn every_input_schema_is_a_valid_object_schema() {
        for tool in tools() {
            let schema = serde_json::to_value(&tool.input_schema).unwrap();
            assert_eq!(
                schema["type"], "object",
                "tool {} must take an object",
                tool.name
            );
            let properties = schema["properties"].as_object().unwrap();
            assert!(
                !properties.is_empty(),
                "tool {} has no properties",
                tool.name
            );
            for (name, property) in properties {
                assert!(
                    property.get("type").is_some() || property.get("description").is_some(),
                    "tool {} property {name} declares nothing",
                    tool.name
                );
            }
            if let Some(required) = schema.get("required").and_then(|value| value.as_array()) {
                for name in required {
                    assert!(
                        properties.contains_key(name.as_str().unwrap()),
                        "tool {} requires an undeclared property {name:?}",
                        tool.name
                    );
                }
            }
        }
    }

    #[test]
    fn reads_come_before_writes() {
        let flags: Vec<bool> = tools()
            .iter()
            .map(|tool| tool.annotations.as_ref().unwrap().read_only_hint.unwrap())
            .collect();
        let first_write = flags.iter().position(|read_only| !read_only).unwrap();
        assert!(
            flags[first_write..].iter().all(|read_only| !read_only),
            "a read is listed after a write"
        );
    }

    #[test]
    fn reads_are_read_only_and_writes_are_not() {
        for tool in tools() {
            let annotations = tool.annotations.as_ref().unwrap();
            let read_only = annotations.read_only_hint.unwrap();
            assert_eq!(
                read_only,
                matches!(
                    tool.name.as_ref(),
                    "list_traces"
                        | "get_trace"
                        | "list_sessions"
                        | "get_session"
                        | "list_targets"
                        | "list_suites"
                        | "get_suite_source"
                        | "list_runs"
                        | "get_run"
                        | "compare_runs"
                        | "list_prompts"
                        | "get_prompt"
                        | "list_datasets"
                        | "list_run_trials"
                        | "get_overview"
                        | "list_alerts"
                        | "list_judges"
                        | "get_redteam_catalog"
                        | "list_redteam_scans"
                        | "get_redteam_scan"
                ),
                "tool {} read_onlyHint",
                tool.name
            );
            assert!(
                tool.description.is_some() && tool.description.as_deref().unwrap().len() > 40,
                "tool {} needs an agent-facing description",
                tool.name
            );
        }
    }
}

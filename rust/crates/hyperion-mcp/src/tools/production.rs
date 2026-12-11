//! Production health and the signals on production traces: the overview, alerts, judges,
//! feedback and scores.

use rmcp::model::Tool;
use serde_json::json;

use super::{array_of, cursor, limit, project, read, string, string_enum, write};

pub(super) fn reads() -> Vec<Tool> {
    vec![
        read(
            "get_overview",
            "Get the project overview",
            "Get the project's health at a glance: every live target with its latest version, its latest and previous run, the pass-rate change between them and its open alerts, plus the most recent runs. Start here to see what changed or what is failing.",
            &[project()],
            &[],
        ),
        read(
            "list_alerts",
            "List alerts",
            "List the alerts the project's SLOs raised, newest first, each with its SLO, state, measured value and when it fired or resolved. Paginated with `cursor` and `limit`; see `list_traces`.",
            &[
                project(),
                (
                    "state",
                    string_enum("Only alerts in this state.", &["firing", "resolved"]),
                ),
                limit(),
                cursor(),
            ],
            &[],
        ),
        read(
            "list_judges",
            "List judges",
            "List the LLM judges that score cases and production traces, each with its provider, model, whether it is the project's default, and its agreement with human labels when it has been calibrated. Paginated with `cursor` and `limit`; see `list_traces`.",
            &[project(), limit(), cursor()],
            &[],
        ),
    ]
}

pub(super) fn writes() -> Vec<Tool> {
    vec![
        write(
            "add_feedback",
            "Add feedback",
            "Record a thumb up or down on a production trace, with an optional comment. A thumb down also puts the trace in the project's review queue. Returns the stored feedback. Needs an API key with the `write` scope. Each call records again, so it is not idempotent.",
            &[
                project(),
                (
                    "traceId",
                    string("The trace id or W3C trace id the feedback is about."),
                ),
                (
                    "value",
                    json!({"type": "integer", "enum": [1, -1], "description": "1 for a thumb up, -1 for a thumb down."}),
                ),
                (
                    "comment",
                    string("Why, in at most 2000 characters. Omit it for none."),
                ),
                (
                    "externalUserId",
                    string(
                        "The end user in the host product this feedback speaks for, or omit it.",
                    ),
                ),
            ],
            &["traceId", "value"],
            false,
        ),
        write(
            "add_scores",
            "Add scores",
            "Attach scores to production traces, such as the result of a check that ran outside Hyperion; they show in the trace explorer and count towards SLOs. Between 1 and 100 scores per call. Returns the stored scores. Needs an API key with the `write` or `ingest` scope. Each call stores again, so it is not idempotent.",
            &[
                project(),
                (
                    "scores",
                    array_of(
                        "The scores to store.",
                        json!({
                            "type": "object",
                            "additionalProperties": false,
                            "required": ["traceId", "metric", "value"],
                            "properties": {
                                "traceId": {"type": "string", "description": "The trace id or W3C trace id."},
                                "spanId": {"type": "string", "description": "The span the score is about, or omit it for the whole trace."},
                                "metric": {"type": "string", "description": "The metric name, such as `groundedness`."},
                                "value": {"type": "number", "minimum": 0, "maximum": 1, "description": "The score, from 0 to 1."},
                                "isPassed": {"type": "boolean", "description": "Pass or fail. Omit it to pass at 0.5 or above."},
                                "reason": {"type": "string", "description": "Why, in at most 4 KiB."}
                            }
                        }),
                    ),
                ),
            ],
            &["scores"],
            false,
        ),
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
mod tests {
    use super::writes;

    #[test]
    fn score_items_carry_their_own_schema() {
        let tools = writes();
        let scores = tools.iter().find(|tool| tool.name == "add_scores").unwrap();
        let schema = serde_json::to_value(&scores.input_schema).unwrap();
        let items = &schema["properties"]["scores"]["items"];
        assert_eq!(
            items["required"],
            serde_json::json!(["traceId", "metric", "value"])
        );
        assert_eq!(items["properties"]["value"]["maximum"], 1);
    }
}

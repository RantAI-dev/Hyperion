//! Changing and calling targets: publish a version, replay a production trace, and call a target
//! once from the playground. The playground's ad-hoc target config is not offered here: it can
//! send the project's secrets to any address, so it stays an admin's action in the web app.

use rmcp::model::Tool;
use serde_json::json;

use super::{any, array_of, calls_out, project, string, write};

pub(super) fn writes() -> Vec<Tool> {
    vec![
        write(
            "publish_target_version",
            "Publish a target version",
            "Record a new version of a target after a change ships: a new model, prompt, tool set or knowledge base. The suites bound to the target run against it on their own, as its triggers say. Returns `{version, runs}`, the runs it queued. The target is named by id or key. Needs an API key with the `write` scope. Each call adds a version, so it is not idempotent.",
            &[
                project(),
                ("target", string("The target id or key.")),
                (
                    "label",
                    string("A human label for the version, such as a release name or git SHA."),
                ),
                ("model", string("The model the version uses, or omit it.")),
                (
                    "changeKinds",
                    array_of(
                        "What changed, which decides the suites that run. Omit it for `publish`.",
                        json!({"type": "string", "enum": ["publish", "model_change", "knowledge_update", "prompt_change", "schedule", "manual"]}),
                    ),
                ),
                (
                    "promptRevisions",
                    any(
                        "The prompt versions this version uses, as a JSON object. Omit it for none.",
                    ),
                ),
                (
                    "toolSet",
                    any("The tools the agent can call, as a JSON array. Omit it for none."),
                ),
                (
                    "kbSnapshotHash",
                    string("A hash of the knowledge base snapshot, or omit it."),
                ),
                (
                    "configOverride",
                    any("Changes to the target's call config for this version, as a JSON object."),
                ),
                (
                    "metadata",
                    any("Anything else to keep with the version, as a JSON object."),
                ),
            ],
            &["target"],
            false,
        ),
        calls_out(write(
            "replay_trace",
            "Replay a trace",
            "Send a production trace's input to a target version again and return the new answer, without storing it. Use it to check whether a fix changes the answer to a real conversation. At most 60 playground calls per project per minute. Needs an API key with the `write` scope.",
            &[
                project(),
                ("traceId", string("The trace id or W3C trace id to replay.")),
                (
                    "targetVersionId",
                    string(
                        "The target version to send it to, from `list_targets` or `get_overview`.",
                    ),
                ),
            ],
            &["traceId", "targetVersionId"],
            false,
        )),
        calls_out(write(
            "run_playground",
            "Call a target",
            "Call one of the project's targets once with messages and template variables, and return its answer, latency and cost, without storing it. At most 60 playground calls per project per minute. Needs an API key with the `write` scope.",
            &[
                project(),
                (
                    "targetId",
                    string("The target to call. Omit it when `targetKey` is given."),
                ),
                (
                    "targetKey",
                    string("The target key. Omit it when `targetId` is given."),
                ),
                (
                    "messages",
                    array_of(
                        "The conversation to send, oldest first.",
                        json!({
                            "type": "object",
                            "required": ["role", "content"],
                            "properties": {
                                "role": {"type": "string", "enum": ["system", "user", "assistant", "tool"]},
                                "content": {"type": "string"}
                            }
                        }),
                    ),
                ),
                (
                    "vars",
                    any("Values for the target's template variables, as a JSON object."),
                ),
            ],
            &[],
            false,
        )),
    ]
}

#[cfg(test)]
#[allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
mod tests {
    use super::writes;

    #[test]
    fn playground_offers_no_ad_hoc_config() {
        let tools = writes();
        let playground = tools
            .iter()
            .find(|tool| tool.name == "run_playground")
            .unwrap();
        let schema = serde_json::to_value(&playground.input_schema).unwrap();
        assert!(schema["properties"].get("targetConfig").is_none());
        assert_eq!(schema["additionalProperties"], false);
    }

    #[test]
    fn tools_that_call_a_target_say_so() {
        for tool in writes() {
            let open_world = tool.annotations.as_ref().unwrap().open_world_hint;
            assert_eq!(
                open_world,
                Some(tool.name != "publish_target_version"),
                "{}",
                tool.name
            );
        }
    }
}

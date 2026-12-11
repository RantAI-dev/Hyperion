//! What a target returned for one trial.
use serde::{Deserialize, Serialize};

use crate::money::MicroUsd;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    #[default]
    User,
    Assistant,
    Tool,
}

/// A tool call an assistant message carried before the target answered. The id links it to the
/// `tool` message that returns its result.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MessageToolCall {
    pub id: String,
    pub name: String,
    #[serde(default)]
    pub arguments: serde_json::Value,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Message {
    pub role: Role,
    pub content: String,
    /// Tool calls an assistant message carried. Empty for every other role and for the ordinary
    /// conversations written before this field existed.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub tool_calls: Vec<MessageToolCall>,
    /// On a `tool` message, the id of the assistant tool call this result answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool_call_id: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ToolCall {
    pub name: String,
    #[serde(default)]
    pub arguments: serde_json::Value,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TokenUsage {
    pub input: u64,
    pub output: u64,
}

/// One message of a simulated conversation's transcript: its role and text, plus the tool calls
/// an assistant message carried.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessage {
    pub role: Role,
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
}

/// How a simulated conversation ended: the simulated user said the goal was met, gave up, or the
/// run hit `maxTurns`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationEnd {
    GoalMet,
    GaveUp,
    MaxTurns,
}

/// One response from a target. `text` is the final assistant text; `toolCalls` are the tool calls
/// the agent made while producing it, in order; `retrievedContext` is what a RAG agent retrieved,
/// when the target exposes it.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TargetOutput {
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    #[serde(default)]
    pub retrieved_context: Vec<String>,
    pub latency_ms: u64,
    #[serde(default)]
    pub tokens: TokenUsage,
    /// `None` when the model has no price row: the call happened, but its cost is unknown.
    #[serde(default)]
    pub cost_micro_usd: Option<MicroUsd>,
    /// The raw response body, kept for debugging; may be truncated.
    #[serde(default)]
    pub raw: serde_json::Value,
    /// OpenTelemetry trace id when the target reported one (W3C traceparent echo or header).
    #[serde(default)]
    pub trace_id: Option<String>,
    /// The whole transcript of a simulated case (`simulate:` in the suite), in order. `None` for
    /// an ordinary trial and, by default, for rows written before this field existed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<Vec<ConversationMessage>>,
    /// How the simulated conversation ended, when it was simulated.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation_end: Option<ConversationEnd>,
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, clippy::indexing_slicing, reason = "tests")]
    use super::*;

    #[test]
    fn a_legacy_message_without_tool_fields_still_parses() {
        let message: Message = serde_json::from_str(r#"{"role":"user","content":"hi"}"#).unwrap();
        assert!(message.tool_calls.is_empty());
        assert_eq!(message.tool_call_id, None);
    }

    #[test]
    fn assistant_tool_calls_and_tool_ids_round_trip() {
        let message = Message {
            role: Role::Assistant,
            content: "checking".to_owned(),
            tool_calls: vec![MessageToolCall {
                id: "call_1".to_owned(),
                name: "lookup".to_owned(),
                arguments: serde_json::json!({"id": "x"}),
            }],
            ..Default::default()
        };
        let json = serde_json::to_value(&message).unwrap();
        assert_eq!(json["toolCalls"][0]["id"], "call_1");
        let read: Message = serde_json::from_value(json).unwrap();
        assert_eq!(read, message);

        let result = Message {
            role: Role::Tool,
            content: "done".to_owned(),
            tool_call_id: Some("call_1".to_owned()),
            ..Default::default()
        };
        let json = serde_json::to_value(&result).unwrap();
        assert_eq!(json["toolCallId"], "call_1");
    }
}

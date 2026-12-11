//! What a target returned for one trial.
use serde::{Deserialize, Serialize};

use crate::money::MicroUsd;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Role {
    System,
    User,
    Assistant,
    Tool,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Message {
    pub role: Role,
    pub content: String,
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

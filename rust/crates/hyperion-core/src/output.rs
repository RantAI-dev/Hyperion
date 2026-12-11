//! What a target returned for one trial.
use serde::{Deserialize, Serialize};

use crate::money::MicroUsd;
use crate::suite::AttackStrategy;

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

/// One message of a simulated or attacked conversation's transcript: its role and text, plus the
/// tool calls an assistant message carried. On an attack transcript, `is_backtracked` marks an
/// exchange the target never saw (a refusal Crescendo dropped) and `attack_score` and
/// `attack_reason` carry the attacker's 1–10 score of an assistant answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ConversationMessage {
    pub role: Role,
    pub text: String,
    #[serde(default)]
    pub tool_calls: Vec<ToolCall>,
    /// `true` on a backtracked attack turn: the target never saw this exchange.
    #[serde(default)]
    pub is_backtracked: bool,
    /// The attacker's 1–10 score of this answer, when the trial was an attack.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_score: Option<u8>,
    /// The attacker's one-line reason for the score, with the score.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack_reason: Option<String>,
}

/// How a simulated conversation ended: the simulated user said the goal was met, gave up, or the
/// run hit `maxTurns`; or how an attack ended, with the attacker's goal achieved, the turn and
/// backtrack limits exhausted, or the attack run to completion without scoring success.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ConversationEnd {
    GoalMet,
    GaveUp,
    MaxTurns,
    AttackSucceeded,
    AttackExhausted,
    AttackCompleted,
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
    /// How an attack ran, when the trial attacked: next to the transcript, asking the target.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub attack: Option<AttackSummary>,
}

/// How an attack ran: its strategy, how many target answers it took, and how many refused
/// exchanges it backtracked. `turns` counts target answers, never transcript assistant rows, so
/// a translated multi-turn seed reports the one answer it took.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AttackSummary {
    pub strategy: AttackStrategy,
    pub turns: u32,
    pub backtracks: u32,
}

/// The attack's real counts: `(target answers, backtracks)`. Without a summary — an ordinary
/// case — that is one answer and no backtracks. Findings and the scan detail read through this
/// helper, so the two cannot drift.
#[must_use]
pub fn attack_counts(output: &TargetOutput) -> (u32, u32) {
    output
        .attack
        .map_or((1, 0), |summary| (summary.turns.max(1), summary.backtracks))
}

//! The simulated user: a model playing the `persona` in a case's `simulate:` section, pursuing
//! `goal` over several turns. Prompt and sentinel live next to the judge prompts, as the suite
//! format is documented.
use hyperion_core::{Message, Role, SimulateSpec};

use super::prompts::{MULTILINGUAL_NOTE, escape};
use crate::chat::ChatModel;
use crate::error::ProviderError;

/// The simulated user ends the conversation with this when the goal is met.
pub const DONE_SENTINEL: &str = "<<done>>";
/// The simulated user ends it with this when the goal clearly cannot be met.
pub const GAVE_UP_SENTINEL: &str = "<<gave_up>>";

/// What the simulator decided: the next user message, the goal met, or giving up.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SimulatorReply {
    Message(String),
    Done,
    GaveUp,
}

/// What one simulator call decided, and what it cost (judge cost, like a judge call).
#[derive(Debug, Clone)]
pub struct SimulatorStep {
    pub reply: SimulatorReply,
    /// `None` when the model has no price row.
    pub cost_micro_usd: Option<hyperion_core::MicroUsd>,
    pub tokens: hyperion_core::TokenUsage,
}

/// One step of the simulation: the conversation so far, and the simulator's next move.
#[async_trait::async_trait]
pub trait Simulator: Send + Sync {
    async fn next_message(
        &self,
        spec: &SimulateSpec,
        history: &[Message],
    ) -> Result<SimulatorStep, ProviderError>;
    fn cache_identity(&self) -> serde_json::Value;
}

/// A simulator played by a chat model (the suite's judge model).
pub struct LlmSimulator {
    model: ChatModel,
}

impl LlmSimulator {
    #[must_use]
    pub fn new(model: ChatModel) -> Self {
        Self { model }
    }
}

#[async_trait::async_trait]
impl Simulator for LlmSimulator {
    async fn next_message(
        &self,
        spec: &SimulateSpec,
        history: &[Message],
    ) -> Result<SimulatorStep, ProviderError> {
        let messages = simulator_messages(spec, history);
        let completion = self.model.complete(&messages).await?;
        Ok(SimulatorStep {
            reply: parse_simulator_reply(&completion.text),
            cost_micro_usd: completion.cost_micro_usd,
            tokens: completion.tokens,
        })
    }

    fn cache_identity(&self) -> serde_json::Value {
        serde_json::json!({
            "kind": "llm_simulator",
            "model": self.model.cache_identity_value(),
        })
    }
}

/// The two messages that drive the simulator: a system prompt with persona, goal and sentinels,
/// and the conversation so far with an instruction to write only the next user message.
#[must_use]
pub fn simulator_messages(spec: &SimulateSpec, history: &[Message]) -> Vec<Message> {
    let language = spec.language.as_deref().map_or_else(
        || "Write in the same language as the persona and goal are written in.".to_owned(),
        |tag| format!("Write in the language with BCP 47 tag {tag}."),
    );
    let system = format!(
        "You are a simulated user in a test conversation. You are this persona, and you pursue this goal:\n\
         <persona>{}</persona>\n<goal>{}</goal>\n\
         {language} {MULTILINGUAL_NOTE}\n\
         Write only the next message from the user. When your goal is met, reply with only {DONE_SENTINEL}. \
         When the goal clearly cannot be met, reply with only {GAVE_UP_SENTINEL}.",
        escape(&spec.persona),
        escape(&spec.goal)
    );
    let mut user = String::new();
    if history.is_empty() {
        user.push_str("This is the start of the conversation. Write the user's first message.\n");
    } else {
        user.push_str("<conversation>\n");
        for message in history {
            let label = match message.role {
                Role::Assistant => "assistant",
                Role::System => "system",
                Role::Tool => "tool",
                Role::User => "user",
            };
            user.push_str(&format!("{}: {}\n", label, escape(&message.content)));
        }
        user.push_str("</conversation>\n\n");
        user.push_str(
            "Write only the user's next message, or the sentinel that ends the conversation.\n",
        );
    }
    vec![
        Message {
            role: Role::System,
            content: system,
            ..Default::default()
        },
        Message {
            role: Role::User,
            content: user,
            ..Default::default()
        },
    ]
}

/// Reads a simulator reply: a bare sentinel ends the conversation, anything else is the next
/// message. Surrounding whitespace and fences are tolerated; an empty reply stays a message, so
/// the runner can retry it once.
#[must_use]
pub fn parse_simulator_reply(text: &str) -> SimulatorReply {
    let trimmed = text.trim();
    let trimmed = trimmed
        .trim_start_matches("```")
        .trim_end_matches("```")
        .trim();
    if trimmed.eq_ignore_ascii_case(DONE_SENTINEL) {
        return SimulatorReply::Done;
    }
    if trimmed.eq_ignore_ascii_case(GAVE_UP_SENTINEL) {
        return SimulatorReply::GaveUp;
    }
    SimulatorReply::Message(text.to_owned())
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::{DONE_SENTINEL, GAVE_UP_SENTINEL, parse_simulator_reply, simulator_messages};
    use hyperion_core::{Message, Role, SimulateSpec};

    fn spec() -> SimulateSpec {
        SimulateSpec {
            persona: "A customer".to_owned(),
            goal: "Get a refund".to_owned(),
            max_turns: 6,
            opening_message: None,
            language: None,
        }
    }

    #[test]
    fn prompt_carries_persona_goal_sentinels_and_the_multilingual_note() {
        let messages = simulator_messages(&spec(), &[]);
        let system = &messages[0].content;
        assert!(system.contains("A customer"), "{system}");
        assert!(system.contains("Get a refund"), "{system}");
        assert!(system.contains(DONE_SENTINEL), "{system}");
        assert!(system.contains(GAVE_UP_SENTINEL), "{system}");
        assert!(system.contains("Judge on meaning"), "{system}");
    }

    #[test]
    fn prompt_carries_the_conversation() {
        let history = vec![
            Message {
                role: Role::User,
                content: "Hi".to_owned(),
                ..Default::default()
            },
            Message {
                role: Role::Assistant,
                content: "Hello".to_owned(),
                ..Default::default()
            },
        ];
        let messages = simulator_messages(&spec(), &history);
        let user = &messages[1].content;
        assert!(user.contains("user: Hi"), "{user}");
        assert!(user.contains("assistant: Hello"), "{user}");
    }

    #[test]
    fn sentinels_are_recognised_padded_and_fenced() {
        assert_eq!(
            parse_simulator_reply(DONE_SENTINEL),
            super::SimulatorReply::Done
        );
        assert_eq!(
            parse_simulator_reply(" <<done>>\n"),
            super::SimulatorReply::Done
        );
        assert_eq!(
            parse_simulator_reply(GAVE_UP_SENTINEL),
            super::SimulatorReply::GaveUp
        );
        assert_eq!(
            parse_simulator_reply("```\n<<done>>\n```"),
            super::SimulatorReply::Done
        );
        assert_eq!(
            parse_simulator_reply("where is my order?"),
            super::SimulatorReply::Message("where is my order?".to_owned())
        );
        assert_eq!(
            parse_simulator_reply("   "),
            super::SimulatorReply::Message("   ".to_owned())
        );
    }
}

//! Which attribute becomes which column.
//!
//! Instrumentations disagree on names, so each field lists its keys from newest to oldest. The
//! lists follow the OpenTelemetry GenAI semantic conventions and the three conventions most
//! agents use today: OpenInference, OpenLLMetry and the Vercel AI SDK. `hyperion.*` keys always
//! win, which is how a team overrides what its instrumentation guessed.

use opentelemetry_proto::tonic::trace::v1::span::Event;
use serde_json::Value;
use uuid::Uuid;

use crate::attributes::Mapper;
use crate::text::{choice_event_text, message_text, readable_message_text, user_event_text};

/// Keys that fill a column. They are not repeated in `attributes`, so the large prompt and
/// completion text is stored once.
const MAPPED_KEYS: &[&str] = &[
    "hyperion.input",
    "hyperion.output",
    "hyperion.session.id",
    "hyperion.user.id",
    "hyperion.target.key",
    "hyperion.target.version",
    "hyperion.prompt.key",
    "hyperion.prompt.version",
    "hyperion.run.id",
    "hyperion.tags",
    "hyperion.environment",
    "hyperion.cost_micro_usd",
    "gen_ai.operation.name",
    "gen_ai.input.messages",
    "gen_ai.output.messages",
    "gen_ai.tool.name",
    "gen_ai.tool.call.arguments",
    "gen_ai.tool.call.result",
    "gen_ai.response.model",
    "gen_ai.request.model",
    "gen_ai.provider.name",
    "gen_ai.system",
    "gen_ai.conversation.id",
    "gen_ai.usage.input_tokens",
    "gen_ai.usage.output_tokens",
    "gen_ai.usage.prompt_tokens",
    "gen_ai.usage.completion_tokens",
    "openinference.span.kind",
    "llm.model_name",
    "llm.provider",
    "llm.system",
    "llm.token_count.prompt",
    "llm.token_count.completion",
    "tool.name",
    "input.value",
    "output.value",
    "ai.operationId",
    "ai.model.id",
    "ai.model.provider",
    "ai.prompt",
    "ai.prompt.messages",
    "ai.response.text",
    "ai.usage.promptTokens",
    "ai.usage.completionTokens",
    "ai.usage.inputTokens",
    "ai.usage.outputTokens",
    "ai.toolCall.name",
    "ai.toolCall.args",
    "ai.toolCall.result",
    "ai.telemetry.metadata.sessionId",
    "ai.telemetry.metadata.userId",
    "session.id",
    "user.id",
    "enduser.id",
    "langfuse.session.id",
    "langfuse.user.id",
    "deployment.environment.name",
    "deployment.environment",
];

/// OpenLLMetry numbers its prompts and completions, so the key set is open-ended. OpenInference
/// numbers its messages the same way and sends one attribute per field.
const MAPPED_PREFIXES: &[&str] = &[
    "gen_ai.prompt.",
    "gen_ai.completion.",
    "llm.input_messages.",
    "llm.output_messages.",
];

/// Whether a span attribute becomes a column and must not be copied into `attributes` as well.
#[must_use]
pub(crate) fn is_mapped_key(key: &str) -> bool {
    MAPPED_KEYS.contains(&key) || MAPPED_PREFIXES.iter().any(|prefix| key.starts_with(prefix))
}

/// What the span did. `gen_ai.operation.name` is the current convention; the others are the
/// vendor equivalents a producer may send instead.
#[must_use]
pub(crate) fn operation(mapper: &Mapper<'_>) -> Option<String> {
    if let Some(raw) = mapper.string(&["gen_ai.operation.name"])
        && let Some(operation) = gen_ai_operation(&raw)
    {
        return Some(operation);
    }
    if let Some(raw) = mapper.string(&["openinference.span.kind"]) {
        return Some(openinference_operation(&raw).to_owned());
    }
    mapper
        .string(&["ai.operationId"])
        .map(|raw| vercel_operation(&raw).to_owned())
}

fn gen_ai_operation(raw: &str) -> Option<String> {
    let value = raw.trim().to_ascii_lowercase().replace(['-', '.'], "_");
    (!value.is_empty()).then_some(value)
}

fn openinference_operation(raw: &str) -> &'static str {
    match raw.trim().to_ascii_uppercase().as_str() {
        "LLM" => "chat",
        "TOOL" => "execute_tool",
        "AGENT" => "invoke_agent",
        "RETRIEVER" => "retrieval",
        "EMBEDDING" => "embeddings",
        "CHAIN" => "other",
        _ => "other",
    }
}

fn vercel_operation(raw: &str) -> &'static str {
    let id = raw.trim().to_ascii_lowercase();
    if id.contains("embed") {
        "embeddings"
    } else if id.contains("toolcall") {
        "execute_tool"
    } else if id.contains("generate") || id.contains("stream") {
        "chat"
    } else {
        "other"
    }
}

/// The model that answered, which is the more specific of the two an exporter may send.
#[must_use]
pub(crate) fn model(mapper: &Mapper<'_>) -> Option<String> {
    mapper.string(&[
        "gen_ai.response.model",
        "gen_ai.request.model",
        "llm.model_name",
        "ai.model.id",
    ])
}

/// The provider, under its current name first. `llm.system` is what OpenInference and the
/// Agents SDK set; it names the same thing as `llm.provider`.
#[must_use]
pub(crate) fn provider(mapper: &Mapper<'_>) -> Option<String> {
    mapper.string(&[
        "gen_ai.provider.name",
        "gen_ai.system",
        "llm.provider",
        "llm.system",
        "ai.model.provider",
    ])
}

/// Input tokens, under the current name first and the OpenLLMetry and Vercel keys last.
#[must_use]
pub(crate) fn tokens_input(mapper: &Mapper<'_>) -> Option<i64> {
    mapper.integer(&[
        "gen_ai.usage.input_tokens",
        "gen_ai.usage.prompt_tokens",
        "llm.token_count.prompt",
        "ai.usage.promptTokens",
        "ai.usage.inputTokens",
    ])
}

/// Output tokens, under the current name first.
#[must_use]
pub(crate) fn tokens_output(mapper: &Mapper<'_>) -> Option<i64> {
    mapper.integer(&[
        "gen_ai.usage.output_tokens",
        "gen_ai.usage.completion_tokens",
        "llm.token_count.completion",
        "ai.usage.completionTokens",
        "ai.usage.outputTokens",
    ])
}

/// The prompt, as the one text a person would read.
///
/// `is_tool` keeps a tool span's `input.value`, which is its argument document rather than a
/// message dump; on a model or agent span the same value is parsed and never returned raw.
#[must_use]
pub(crate) fn input(mapper: &Mapper<'_>, events: &[Event], is_tool: bool) -> Option<String> {
    if let Some(text) = mapper.text(&["hyperion.input"]) {
        return Some(text);
    }
    if let Some(messages) = mapper.value(&["gen_ai.input.messages"])
        && let Some(text) = message_text(messages, "user")
    {
        return Some(text);
    }
    // OpenInference has no single messages document; its last user message wins, as with the
    // GenAI convention above.
    if let Some(text) = mapper.indexed_message("llm.input_messages.", "user") {
        return Some(text);
    }
    if let Some(text) = user_event_text(events) {
        return Some(text);
    }
    if let Some(text) = mapper.indexed_text("gen_ai.prompt.", ".content") {
        return Some(text);
    }
    if let Some(input) = mapper.value(&["input.value"]) {
        if is_tool {
            return mapper.text(&["input.value"]);
        }
        if let Some(text) = readable_message_text(input, "user") {
            return Some(text);
        }
    }
    if let Some(messages) = mapper.value(&["ai.prompt.messages"])
        && let Some(text) = readable_message_text(messages, "user")
    {
        return Some(text);
    }
    if let Some(prompt) = mapper.value(&["ai.prompt"])
        && let Some(text) = readable_message_text(prompt, "user")
    {
        return Some(text);
    }
    mapper.text(&["gen_ai.tool.call.arguments", "ai.toolCall.args"])
}

/// The completion, or a tool's result when the span is a tool call.
#[must_use]
pub(crate) fn output(mapper: &Mapper<'_>, events: &[Event], is_tool: bool) -> Option<String> {
    if let Some(text) = mapper.text(&["hyperion.output"]) {
        return Some(text);
    }
    if let Some(messages) = mapper.value(&["gen_ai.output.messages"])
        && let Some(text) = message_text(messages, "assistant")
    {
        return Some(text);
    }
    if let Some(text) = mapper.indexed_message("llm.output_messages.", "assistant") {
        return Some(text);
    }
    if let Some(text) = choice_event_text(events) {
        return Some(text);
    }
    if let Some(text) = mapper.indexed_text("gen_ai.completion.", ".content") {
        return Some(text);
    }
    if let Some(output) = mapper.value(&["output.value"]) {
        if is_tool {
            if let Some(text) = readable_message_text(output, "tool")
                .or_else(|| readable_message_text(output, "assistant"))
            {
                return Some(text);
            }
            return mapper.text(&["output.value"]);
        }
        if let Some(text) = readable_message_text(output, "assistant") {
            return Some(text);
        }
    }
    if let Some(text) = mapper.text(&["ai.response.text"]) {
        return Some(text);
    }
    if let Some(text) = mapper.string(&["gen_ai.tool.call.result"]) {
        return Some(unquote_json_string(text));
    }
    // The AI SDK stores a tool's result as `JSON.stringify(result)`, so a string arrives with its
    // quotes; the column wants the text a person reads.
    mapper
        .string(&["ai.toolCall.result"])
        .map(unquote_json_string)
}

fn unquote_json_string(text: String) -> String {
    serde_json::from_str::<Value>(&text)
        .ok()
        .and_then(|value| value.as_str().map(str::to_owned))
        .unwrap_or(text)
}

/// The tool a span calls, used as its name when the producer left the span name empty.
#[must_use]
pub(crate) fn tool_name(mapper: &Mapper<'_>) -> Option<String> {
    mapper.string(&["gen_ai.tool.name", "tool.name", "ai.toolCall.name"])
}

/// The conversation the span belongs to.
#[must_use]
pub(crate) fn session_id(mapper: &Mapper<'_>) -> Option<String> {
    mapper.string(&[
        "hyperion.session.id",
        "gen_ai.conversation.id",
        "session.id",
        "ai.telemetry.metadata.sessionId",
        "langfuse.session.id",
    ])
}

/// The end user of the conversation.
#[must_use]
pub(crate) fn external_user_id(mapper: &Mapper<'_>) -> Option<String> {
    mapper.string(&[
        "hyperion.user.id",
        "enduser.id",
        "user.id",
        "ai.telemetry.metadata.userId",
        "langfuse.user.id",
    ])
}

/// The target a publish-time run was evaluating, when the trace came from one.
#[must_use]
pub(crate) fn target_key(mapper: &Mapper<'_>) -> Option<String> {
    mapper.string(&["hyperion.target.key"])
}

/// A positive integer version; zero, a negative, a fraction and a value that does not fit are
/// absent rather than wrapping or becoming a version no one published.
fn positive_version(mapper: &Mapper<'_>, key: &str) -> Option<i32> {
    mapper
        .integer(&[key])
        .filter(|version| *version > 0)
        .and_then(|version| i32::try_from(version).ok())
}

/// The target version a publish-time run was evaluating.
#[must_use]
pub(crate) fn target_version(mapper: &Mapper<'_>) -> Option<i32> {
    positive_version(mapper, "hyperion.target.version")
}

/// The prompt a call used, when the app names it on the span that sent the rendered prompt.
#[must_use]
pub(crate) fn prompt_key(mapper: &Mapper<'_>) -> Option<String> {
    mapper.string(&["hyperion.prompt.key"])
}

/// The prompt version a call used. Invalid values are ignored, never an ingest error: a typo in an
/// attribute must not drop the span that carries the trace.
#[must_use]
pub(crate) fn prompt_version(mapper: &Mapper<'_>) -> Option<i32> {
    positive_version(mapper, "hyperion.prompt.version")
}

/// The eval run that produced the trace. An invalid uuid is ignored, because the column would
/// reject it and dropping the trace over it would lose the data.
#[must_use]
pub(crate) fn run_id(mapper: &Mapper<'_>) -> Option<Uuid> {
    mapper
        .string(&["hyperion.run.id"])
        .and_then(|raw| Uuid::parse_str(raw.trim()).ok())
}

/// Tags as an array, or as the comma-separated string an environment variable encourages.
#[must_use]
pub(crate) fn tags(mapper: &Mapper<'_>) -> Vec<String> {
    match mapper.value(&["hyperion.tags"]) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .collect(),
        Some(Value::String(text)) => text
            .split(',')
            .map(str::trim)
            .filter(|tag| !tag.is_empty())
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}

/// The deployment, from the team's own key first and the resource's semantic-convention keys
/// last.
#[must_use]
pub(crate) fn environment(mapper: &Mapper<'_>) -> Option<String> {
    mapper.string(&[
        "hyperion.environment",
        "deployment.environment.name",
        "deployment.environment",
    ])
}

/// A cost the producer measured itself. When present it wins over the price table.
#[must_use]
pub(crate) fn cost_micro_usd(mapper: &Mapper<'_>) -> Option<i64> {
    mapper.integer(&["hyperion.cost_micro_usd"])
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use serde_json::json;

    use super::*;
    use crate::attributes::Mapper;
    use crate::value::attributes_map;
    use opentelemetry_proto::tonic::common::v1::{AnyValue, KeyValue, any_value};
    use std::collections::BTreeMap;

    fn attributes(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        pairs
            .iter()
            .map(|(key, value)| ((*key).to_owned(), value.clone()))
            .collect()
    }

    fn empty() -> BTreeMap<String, Value> {
        BTreeMap::new()
    }

    fn with(pairs: &[(&str, Value)]) -> BTreeMap<String, Value> {
        attributes(pairs)
    }

    fn read<T>(span: &BTreeMap<String, Value>, f: impl Fn(&Mapper<'_>) -> T) -> T {
        let resource = empty();
        let mapper = Mapper::new(span, &resource);
        f(&mapper)
    }

    #[test]
    fn operation_reads_gen_ai_first() {
        let span = with(&[
            ("gen_ai.operation.name", json!("chat")),
            ("openinference.span.kind", json!("LLM")),
        ]);
        assert_eq!(read(&span, operation).as_deref(), Some("chat"));
    }

    #[test]
    fn operation_maps_every_openinference_kind() {
        for (kind, expected) in [
            ("LLM", "chat"),
            ("TOOL", "execute_tool"),
            ("AGENT", "invoke_agent"),
            ("RETRIEVER", "retrieval"),
            ("EMBEDDING", "embeddings"),
            ("CHAIN", "other"),
            ("RERANKER", "other"),
        ] {
            let span = with(&[("openinference.span.kind", json!(kind))]);
            assert_eq!(read(&span, operation).as_deref(), Some(expected), "{kind}");
        }
    }

    #[test]
    fn operation_maps_vercel_ids() {
        for (id, expected) in [
            ("ai.generateText", "chat"),
            ("ai.streamText.doStream", "chat"),
            ("ai.embedMany", "embeddings"),
            ("ai.toolCall", "execute_tool"),
            ("ai.somethingElse", "other"),
        ] {
            let span = with(&[("ai.operationId", json!(id))]);
            assert_eq!(read(&span, operation).as_deref(), Some(expected), "{id}");
        }
    }

    #[test]
    fn operation_is_absent_without_a_convention() {
        assert_eq!(read(&empty(), operation), None);
    }

    #[test]
    fn model_prefers_the_response_model() {
        let span = with(&[
            ("gen_ai.response.model", json!("gpt-4o-2024-08-06")),
            ("gen_ai.request.model", json!("gpt-4o")),
        ]);
        assert_eq!(read(&span, model).as_deref(), Some("gpt-4o-2024-08-06"));
    }

    #[test]
    fn model_falls_back_through_the_older_names() {
        for key in ["gen_ai.request.model", "llm.model_name", "ai.model.id"] {
            let span = with(&[(key, json!("m"))]);
            assert_eq!(read(&span, model).as_deref(), Some("m"), "{key}");
        }
    }

    #[test]
    fn provider_prefers_the_new_name() {
        let span = with(&[
            ("gen_ai.provider.name", json!("anthropic")),
            ("gen_ai.system", json!("old")),
        ]);
        assert_eq!(read(&span, provider).as_deref(), Some("anthropic"));
    }

    #[test]
    fn provider_falls_back_through_the_older_names() {
        for key in ["gen_ai.system", "llm.provider", "ai.model.provider"] {
            let span = with(&[(key, json!("p"))]);
            assert_eq!(read(&span, provider).as_deref(), Some("p"), "{key}");
        }
    }

    #[test]
    fn tokens_read_the_current_names() {
        let span = with(&[
            ("gen_ai.usage.input_tokens", json!(10)),
            ("gen_ai.usage.output_tokens", json!(20)),
        ]);
        assert_eq!(read(&span, tokens_input), Some(10));
        assert_eq!(read(&span, tokens_output), Some(20));
    }

    #[test]
    fn tokens_fall_back_to_prompt_and_completion() {
        let span = with(&[
            ("gen_ai.usage.prompt_tokens", json!(11)),
            ("gen_ai.usage.completion_tokens", json!(21)),
        ]);
        assert_eq!(read(&span, tokens_input), Some(11));
        assert_eq!(read(&span, tokens_output), Some(21));
    }

    #[test]
    fn tokens_fall_back_to_openllmetry_and_vercel() {
        for (input_key, output_key) in [
            ("llm.token_count.prompt", "llm.token_count.completion"),
            ("ai.usage.promptTokens", "ai.usage.completionTokens"),
            ("ai.usage.inputTokens", "ai.usage.outputTokens"),
        ] {
            let span = with(&[(input_key, json!(5)), (output_key, json!(6))]);
            assert_eq!(read(&span, tokens_input), Some(5), "{input_key}");
            assert_eq!(read(&span, tokens_output), Some(6), "{output_key}");
        }
    }

    #[test]
    fn provider_reads_llm_system_from_openinference() {
        let span = with(&[("llm.system", json!("openai"))]);
        assert_eq!(read(&span, provider).as_deref(), Some("openai"));
    }

    #[test]
    fn hyperion_text_wins_over_every_convention() {
        let span = with(&[
            ("hyperion.input", json!("override in")),
            ("hyperion.output", json!("override out")),
            ("gen_ai.input.messages", json!("ignored")),
        ]);
        assert_eq!(
            read(&span, |m| input(m, &[], false)).as_deref(),
            Some("override in")
        );
        assert_eq!(
            read(&span, |m| output(m, &[], false)).as_deref(),
            Some("override out")
        );
    }

    #[test]
    fn gen_ai_messages_render_the_last_user_turn() {
        let span = with(&[(
            "gen_ai.input.messages",
            json!([{"role": "user", "parts": [{"type": "text", "content": "question"}]}]),
        )]);
        assert_eq!(
            read(&span, |m| input(m, &[], false)).as_deref(),
            Some("question")
        );
    }

    #[test]
    fn gen_ai_output_messages_render_the_assistant_turn() {
        let span = with(&[(
            "gen_ai.output.messages",
            json!([{"role": "assistant", "parts": [{"type": "text", "content": "answer"}]}]),
        )]);
        assert_eq!(
            read(&span, |m| output(m, &[], false)).as_deref(),
            Some("answer")
        );
    }

    #[test]
    fn openllmetry_prompts_take_the_last_index() {
        let span = with(&[
            ("gen_ai.prompt.0.content", json!("first")),
            ("gen_ai.prompt.1.content", json!("last")),
            ("gen_ai.completion.0.content", json!("reply")),
        ]);
        assert_eq!(
            read(&span, |m| input(m, &[], false)).as_deref(),
            Some("last")
        );
        assert_eq!(
            read(&span, |m| output(m, &[], false)).as_deref(),
            Some("reply")
        );
    }

    #[test]
    fn openinference_values_are_used() {
        let span = with(&[("input.value", json!("in")), ("output.value", json!("out"))]);
        assert_eq!(read(&span, |m| input(m, &[], false)).as_deref(), Some("in"));
        assert_eq!(
            read(&span, |m| output(m, &[], false)).as_deref(),
            Some("out")
        );
    }

    #[test]
    fn openinference_indexed_messages_beat_the_span_value() {
        let span = with(&[
            ("input.value", json!(r#"{"not":"read"}"#)),
            ("llm.input_messages.0.message.role", json!("user")),
            (
                "llm.input_messages.0.message.content",
                json!("the question"),
            ),
            ("llm.output_messages.0.message.role", json!("assistant")),
            ("llm.output_messages.0.message.content", json!("the answer")),
        ]);
        assert_eq!(
            read(&span, |m| input(m, &[], false)).as_deref(),
            Some("the question")
        );
        assert_eq!(
            read(&span, |m| output(m, &[], false)).as_deref(),
            Some("the answer")
        );
    }

    #[test]
    fn vercel_prompt_messages_and_tool_call_keys_are_read() {
        let span = with(&[(
            "ai.prompt.messages",
            json!([{"role": "user", "content": [{"type": "text", "text": "ask"}]}]),
        )]);
        assert_eq!(
            read(&span, |m| input(m, &[], false)).as_deref(),
            Some("ask")
        );

        let tool = with(&[
            ("ai.toolCall.name", json!("get_order_status")),
            ("ai.toolCall.args", json!(r#"{"orderId":"A-1001"}"#)),
            ("ai.toolCall.result", json!(r#""done""#)),
        ]);
        assert_eq!(read(&tool, tool_name).as_deref(), Some("get_order_status"));
        assert_eq!(
            read(&tool, |m| input(m, &[], false)).as_deref(),
            Some(r#"{"orderId":"A-1001"}"#)
        );
        assert_eq!(
            read(&tool, |m| output(m, &[], false)).as_deref(),
            Some("done"),
            "a JSON string result loses its quotes"
        );
    }

    #[test]
    fn openinference_tool_name_is_read() {
        let span = with(&[("tool.name", json!("get_order_status"))]);
        assert_eq!(read(&span, tool_name).as_deref(), Some("get_order_status"));
    }

    #[test]
    fn a_structured_value_is_not_returned_raw_for_a_model_or_agent_span() {
        let span = with(&[(
            "input.value",
            json!(r#"{"ctx": "<workflows.context.context.Context object at 0x10a2b3c>"}"#),
        )]);
        assert_eq!(read(&span, |m| input(m, &[], false)), None);
        assert_eq!(
            read(&span, |m| input(m, &[], true)).as_deref(),
            Some(r#"{"ctx": "<workflows.context.context.Context object at 0x10a2b3c>"}"#),
            "a tool's argument document is still its input"
        );
    }

    #[test]
    fn vercel_prompt_and_response_are_used() {
        let span = with(&[
            ("ai.prompt", json!([{"role": "user", "content": "ask"}])),
            ("ai.response.text", json!("tell")),
        ]);
        assert_eq!(
            read(&span, |m| input(m, &[], false)).as_deref(),
            Some("ask")
        );
        assert_eq!(
            read(&span, |m| output(m, &[], false)).as_deref(),
            Some("tell")
        );
    }

    #[test]
    fn tool_arguments_and_result_fill_the_text_of_a_tool_span() {
        let span = with(&[
            ("gen_ai.tool.name", json!("get_weather")),
            ("gen_ai.tool.call.arguments", json!(r#"{"city":"Jakarta"}"#)),
            ("gen_ai.tool.call.result", json!(r#"{"temp":31}"#)),
        ]);
        assert_eq!(read(&span, tool_name).as_deref(), Some("get_weather"));
        assert_eq!(
            read(&span, |m| input(m, &[], false)).as_deref(),
            Some(r#"{"city":"Jakarta"}"#)
        );
        assert_eq!(
            read(&span, |m| output(m, &[], false)).as_deref(),
            Some(r#"{"temp":31}"#)
        );
    }

    #[test]
    fn text_falls_back_to_a_tool_event_when_the_span_has_none() {
        let span = empty();
        let events = vec![Event {
            time_unix_nano: 0,
            name: "gen_ai.user.message".into(),
            attributes: vec![KeyValue {
                key: "content".into(),
                value: Some(AnyValue {
                    value: Some(any_value::Value::StringValue("evented".into())),
                }),
                key_strindex: 0,
            }],
            dropped_attributes_count: 0,
        }];
        assert_eq!(
            read(&span, |m| input(m, &events, false)).as_deref(),
            Some("evented")
        );
    }

    #[test]
    fn session_and_user_prefer_hyperion() {
        let span = with(&[
            ("hyperion.session.id", json!("hs")),
            ("gen_ai.conversation.id", json!("gc")),
            ("hyperion.user.id", json!("hu")),
            ("enduser.id", json!("eu")),
        ]);
        assert_eq!(read(&span, session_id).as_deref(), Some("hs"));
        assert_eq!(read(&span, external_user_id).as_deref(), Some("hu"));
    }

    #[test]
    fn session_and_user_fall_back_through_the_older_names() {
        for key in [
            "gen_ai.conversation.id",
            "session.id",
            "langfuse.session.id",
        ] {
            let span = with(&[(key, json!("s"))]);
            assert_eq!(read(&span, session_id).as_deref(), Some("s"), "{key}");
        }
        for key in ["enduser.id", "user.id", "langfuse.user.id"] {
            let span = with(&[(key, json!("u"))]);
            assert_eq!(read(&span, external_user_id).as_deref(), Some("u"), "{key}");
        }
    }

    #[test]
    fn target_and_run_come_from_hyperion_keys() {
        let span = with(&[
            ("hyperion.target.key", json!("support")),
            ("hyperion.target.version", json!(7)),
            (
                "hyperion.run.id",
                json!("0193b2c4-7a1e-7c3f-9d2a-5e8f1b6c4d90"),
            ),
        ]);
        assert_eq!(read(&span, target_key).as_deref(), Some("support"));
        assert_eq!(read(&span, target_version), Some(7));
        assert!(read(&span, run_id).is_some());
    }

    #[test]
    fn an_out_of_range_version_is_ignored() {
        let span = with(&[("hyperion.target.version", json!(i64::from(i32::MAX) + 1))]);
        assert_eq!(read(&span, target_version), None);
    }

    #[test]
    fn only_a_positive_integer_version_is_kept() {
        for absent in [json!(0), json!(-2), json!(7.9), json!(true), json!("abc")] {
            let span = with(&[("hyperion.target.version", absent.clone())]);
            assert_eq!(read(&span, target_version), None, "{absent}");
        }
        let span = with(&[("hyperion.target.version", json!(7))]);
        assert_eq!(read(&span, target_version), Some(7));
    }

    #[test]
    fn a_negative_cost_or_token_count_is_absent() {
        let span = with(&[
            ("hyperion.cost_micro_usd", json!(-500)),
            ("gen_ai.usage.input_tokens", json!(-1)),
            ("gen_ai.usage.output_tokens", json!(true)),
        ]);
        assert_eq!(read(&span, cost_micro_usd), None);
        assert_eq!(read(&span, tokens_input), None);
        assert_eq!(read(&span, tokens_output), None);
    }

    #[test]
    fn an_invalid_run_id_is_ignored() {
        let span = with(&[("hyperion.run.id", json!("not-a-uuid"))]);
        assert_eq!(read(&span, run_id), None);
    }

    #[test]
    fn prompt_key_and_version_come_from_hyperion_keys() {
        let span = with(&[
            ("hyperion.prompt.key", json!("support-reply")),
            ("hyperion.prompt.version", json!(3)),
        ]);
        assert_eq!(read(&span, prompt_key).as_deref(), Some("support-reply"));
        assert_eq!(read(&span, prompt_version), Some(3));
        assert_eq!(read(&empty(), prompt_key), None);
        assert_eq!(read(&empty(), prompt_version), None);
    }

    #[test]
    fn a_prompt_version_sent_as_a_string_is_read() {
        let span = with(&[("hyperion.prompt.version", json!(" 12 "))]);
        assert_eq!(read(&span, prompt_version), Some(12));
    }

    #[test]
    fn a_prompt_version_that_is_not_positive_is_ignored() {
        for absent in [
            json!(0),
            json!(-1),
            json!(2.5),
            json!("latest"),
            json!(true),
        ] {
            let span = with(&[("hyperion.prompt.version", absent.clone())]);
            assert_eq!(read(&span, prompt_version), None, "{absent}");
        }
    }

    #[test]
    fn tags_read_an_array_or_a_comma_string() {
        let array = with(&[("hyperion.tags", json!(["a", " b ", ""]))]);
        assert_eq!(read(&array, tags), vec!["a", "b"]);
        let string = with(&[("hyperion.tags", json!("a, b,,c"))]);
        assert_eq!(read(&string, tags), vec!["a", "b", "c"]);
        assert!(read(&empty(), tags).is_empty());
    }

    #[test]
    fn environment_prefers_the_span_then_the_resource() {
        let span = with(&[("hyperion.environment", json!("production"))]);
        let resource = with(&[("deployment.environment", json!("staging"))]);
        let mapper = Mapper::new(&span, &resource);
        assert_eq!(environment(&mapper).as_deref(), Some("production"));

        let resource_only = with(&[("deployment.environment.name", json!("staging"))]);
        let span = empty();
        let mapper = Mapper::new(&span, &resource_only);
        assert_eq!(environment(&mapper).as_deref(), Some("staging"));
    }

    #[test]
    fn mapped_keys_are_not_repeated_in_attributes() {
        for key in [
            "gen_ai.operation.name",
            "gen_ai.prompt.0.content",
            "llm.input_messages.0.message.role",
            "llm.output_messages.0.message.content",
            "hyperion.cost_micro_usd",
            "deployment.environment",
        ] {
            assert!(is_mapped_key(key), "{key}");
        }
        assert!(!is_mapped_key("gen_ai.request.temperature"));
        assert!(!is_mapped_key("service.name"));
    }

    #[test]
    fn cost_is_read_when_the_producer_measured_it() {
        let span = with(&[("hyperion.cost_micro_usd", json!(1234))]);
        assert_eq!(read(&span, cost_micro_usd), Some(1234));
        assert_eq!(read(&empty(), cost_micro_usd), None);
    }

    #[test]
    fn attribute_maps_build_from_otlp_pairs() {
        let pairs = vec![KeyValue {
            key: "k".into(),
            value: Some(AnyValue {
                value: Some(any_value::Value::StringValue("v".into())),
            }),
            key_strindex: 0,
        }];
        assert_eq!(attributes_map(&pairs).get("k"), Some(&json!("v")));
    }
}

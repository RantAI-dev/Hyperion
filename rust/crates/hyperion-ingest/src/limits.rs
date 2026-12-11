//! The caps a request is held to, so one producer cannot exhaust memory or the database.

/// Defaults are the ones the API uses unless `HYPERION_` configuration lowers them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Limits {
    /// Spans accepted per request; the rest are rejected with
    /// [`RejectReason::TooManySpans`](crate::RejectReason::TooManySpans).
    pub max_spans: usize,
    /// Bytes accepted in one request body, before parsing. Bigger bodies are
    /// [`IngestError::BodyTooLarge`](crate::IngestError::BodyTooLarge). This is the size after
    /// decompression: the caller must cap the decompressed size too, or a small compressed body
    /// can still arrive here enormous.
    pub max_body_bytes: usize,
    /// Bytes kept from prompt, completion, span name and status message text.
    pub max_text_bytes: usize,
    /// Bytes kept from one attribute value (and, recursively, one string inside it).
    pub max_attribute_bytes: usize,
    /// Attributes kept on one span. The keys are sorted first, so which ones survive does not
    /// depend on the order the producer sent them.
    pub max_attributes_per_span: usize,
    /// Bytes allowed in one attribute key. A longer key is dropped.
    pub max_key_bytes: usize,
    /// Events kept on one span; the rest are dropped.
    pub max_events_per_span: usize,
    /// Highest OpenInference message index read from one span. A producer can send
    /// `llm.input_messages.4000000000.message.role`; scanning for it must not cost more than a
    /// bounded number of indices.
    pub max_message_index: u64,
}

impl Default for Limits {
    fn default() -> Self {
        Self {
            max_spans: 10_000,
            max_body_bytes: 10 * 1024 * 1024,
            max_text_bytes: 65_536,
            max_attribute_bytes: 8_192,
            max_attributes_per_span: 256,
            max_key_bytes: 256,
            max_events_per_span: 128,
            max_message_index: 10_000,
        }
    }
}

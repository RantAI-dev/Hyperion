#![allow(
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    reason = "tests"
)]
//! What each recorded framework export becomes, field by field.
//!
//! Every fixture is the OTLP/HTTP body the example program sent to the capture server, renamed.
//! The recordings are described in `examples/integrations/<framework>/README.md`; these tests are
//! the reason the recordings exist: an instrumentor upgrade that stops sending a key fails here
//! before it reaches a user.

use hyperion_ingest::{
    Batch, CostFn, Encoding, Limits, SpanKind, SpanRow, TraceDelta, decode, normalise, trace_model,
};

struct NoCost;

impl CostFn for NoCost {
    fn cost_micro_usd(
        &self,
        _provider: Option<&str>,
        _model: &str,
        _tokens_in: i64,
        _tokens_out: i64,
    ) -> Option<i64> {
        None
    }
}

fn json(body: &str) -> Batch {
    let request = decode(body.as_bytes(), Encoding::Json).expect("the fixture is OTLP/JSON");
    normalise(&request, &Limits::default(), &NoCost)
}

fn protobuf(body: &[u8]) -> Batch {
    let request = decode(body, Encoding::Protobuf).expect("the fixture is OTLP/protobuf");
    normalise(&request, &Limits::default(), &NoCost)
}

fn trace(batch: &Batch) -> &TraceDelta {
    assert_eq!(batch.rejected.len(), 0, "an accepted export");
    assert_eq!(batch.traces.len(), 1, "one trace per program run");
    &batch.traces[0]
}

fn root(batch: &Batch) -> &SpanRow {
    let roots: Vec<&SpanRow> = batch
        .spans
        .iter()
        .filter(|span| span.parent_span_id.is_none())
        .collect();
    assert_eq!(
        roots.len(),
        1,
        "the program's own turn span is the only root"
    );
    roots[0]
}

fn by_id<'a>(batch: &'a Batch, span_id: &str) -> &'a SpanRow {
    batch
        .spans
        .iter()
        .find(|span| span.span_id == span_id)
        .expect("the parent span is in the same export")
}

fn with_operation<'a>(batch: &'a Batch, operation: &str) -> Vec<&'a SpanRow> {
    batch
        .spans
        .iter()
        .filter(|span| span.operation.as_deref() == Some(operation))
        .collect()
}

fn tool_span(batch: &Batch) -> &SpanRow {
    let tools = with_operation(batch, "execute_tool");
    assert_eq!(tools.len(), 1, "the model called one tool");
    tools[0]
}

fn assert_identity(trace: &TraceDelta) {
    assert_eq!(trace.session_id.as_deref(), Some("demo-session-1"));
    assert_eq!(trace.external_user_id.as_deref(), Some("demo-user-1"));
}

#[test]
fn openai_python_export_keeps_the_genai_message_text_and_manual_tool_span() {
    let batch = protobuf(include_bytes!("fixtures/openai-python.pb"));
    let trace = trace(&batch);
    assert_identity(trace);
    assert!(
        !trace.has_root_span,
        "the programs share a non-recording context; no wrapper span is exported"
    );
    assert_eq!(trace.input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        trace.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert_eq!(trace_model(&batch.spans).as_deref(), Some("gpt-4o-mini"));
    assert_eq!((trace.tokens_input, trace.tokens_output), (84, 14));

    let chats = with_operation(&batch, "chat");
    assert_eq!(
        chats.len(),
        2,
        "the first call asks for the tool, the second answers"
    );
    assert_eq!(chats[0].kind, SpanKind::Client);
    assert_eq!(chats[0].provider.as_deref(), Some("openai"));
    assert_eq!(chats[0].input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!((chats[1].tokens_input, chats[1].tokens_output), (42, 7));
    assert_eq!(
        chats[1].output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow."),
        "the second GenAI output message is the answer"
    );

    let tool = tool_span(&batch);
    assert_eq!(tool.name, "get_order_status");
    assert_eq!(tool.input.as_deref(), Some(r#"{"orderId":"A-1001"}"#));
    assert!(
        tool.output
            .as_deref()
            .unwrap()
            .contains("\"status\": \"shipped\""),
        "{:?}",
        tool.output
    );
    assert!(
        batch
            .spans
            .iter()
            .all(|span| span.span_id != tool.parent_span_id.clone().unwrap()),
        "the parent context is not exported"
    );
}

#[test]
fn openai_agents_export_reads_openinference_messages_and_the_tool_span() {
    let batch = protobuf(include_bytes!("fixtures/openai-agents-sdk.pb"));
    let trace = trace(&batch);
    assert_identity(trace);
    assert_eq!(trace.input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        trace.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert_eq!(trace_model(&batch.spans).as_deref(), Some("gpt-4o-mini"));
    assert_eq!((trace.tokens_input, trace.tokens_output), (84, 14));

    let root = root(&batch);
    assert_eq!(root.name, "Agent workflow");
    assert_eq!(
        with_operation(&batch, "invoke_agent").len(),
        2,
        "the SDK's agent and its workflow are agent spans"
    );

    let tool = tool_span(&batch);
    assert_eq!(tool.name, "get_order_status");
    assert_eq!(tool.input.as_deref(), Some(r#"{"orderId":"A-1001"}"#));
    assert_eq!(
        tool.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    let parent = by_id(
        &batch,
        tool.parent_span_id.as_deref().expect("a parent span"),
    );
    assert_eq!(parent.name, "turn");
    let grandparent = by_id(
        &batch,
        parent
            .parent_span_id
            .as_deref()
            .expect("the agent above the turn"),
    );
    assert_eq!(grandparent.name, "support-agent");
    assert_eq!(grandparent.operation.as_deref(), Some("invoke_agent"));

    let chats = with_operation(&batch, "chat");
    assert_eq!(chats.len(), 2);
    assert_eq!(chats[0].provider.as_deref(), Some("openai"), "llm.system");
    assert_eq!((chats[0].tokens_input, chats[0].tokens_output), (42, 7));
    assert_eq!(chats[0].input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        chats[1].output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
}

#[test]
fn langchain_langgraph_export_reads_session_metadata_and_indexed_messages() {
    let batch = protobuf(include_bytes!("fixtures/langchain-langgraph.pb"));
    let trace = trace(&batch);
    assert_identity(trace);
    assert_eq!(trace.input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        trace.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert_eq!(trace_model(&batch.spans).as_deref(), Some("gpt-4o-mini"));
    assert_eq!((trace.tokens_input, trace.tokens_output), (84, 14));

    let root = root(&batch);
    assert_eq!(root.name, "support-agent");
    assert_eq!(root.operation.as_deref(), Some("invoke_agent"));
    assert_eq!(root.input.as_deref(), Some("Where is order A-1001?"));

    let chats = with_operation(&batch, "chat");
    assert_eq!(chats.len(), 2);
    assert_eq!(chats[0].input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        chats[1].output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert_eq!(chats[0].provider.as_deref(), Some("openai"));

    let tool = tool_span(&batch);
    assert_eq!(tool.name, "get_order_status");
    assert_eq!(tool.input.as_deref(), Some("A-1001"));
    assert!(
        tool.output.as_deref().unwrap().contains("has shipped"),
        "{:?}",
        tool.output
    );
    assert!(tool.parent_span_id.is_some());
}

#[test]
fn llamaindex_export_reads_tool_name_and_nested_tool_text() {
    let batch = protobuf(include_bytes!("fixtures/llamaindex.pb"));
    let trace = trace(&batch);
    assert_identity(trace);
    assert_eq!(trace.input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        trace.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert_eq!(trace_model(&batch.spans).as_deref(), Some("gpt-4o-mini"));
    assert_eq!((trace.tokens_input, trace.tokens_output), (84, 14));
    assert_eq!(root(&batch).name, "FunctionAgent.run");
    assert!(
        !trace.output.as_deref().unwrap().contains("object at 0x"),
        "workflow state stays out of the trace text"
    );

    // LlamaIndex wraps each call in a prepare span and a stream span; only the latter carries
    // token counts.
    let chats: Vec<&SpanRow> = with_operation(&batch, "chat")
        .into_iter()
        .filter(|span| span.tokens_input > 0)
        .collect();
    assert_eq!(chats.len(), 2);
    assert_eq!(chats[0].input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(chats[0].provider.as_deref(), Some("openai"));
    assert_eq!(
        chats[1].output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );

    let tool = tool_span(&batch);
    assert_eq!(tool.name, "get_order_status", "the span name is the tool");
    assert!(
        tool.input
            .as_deref()
            .unwrap()
            .contains("\"orderId\": \"A-1001\""),
        "{:?}",
        tool.input
    );
    assert!(
        tool.output.as_deref().unwrap().contains("has shipped"),
        "{:?}",
        tool.output
    );
    assert!(tool.parent_span_id.is_some());
}

#[test]
fn crewai_export_reads_event_listener_llm_and_tool_spans() {
    let batch = protobuf(include_bytes!("fixtures/crewai.pb"));
    let trace = trace(&batch);
    assert_identity(trace);
    // CrewAI puts the task description at the top of the agent's prompt, followed by the output
    // criteria it generated; the question is the readable part.
    assert!(
        trace
            .input
            .as_deref()
            .unwrap()
            .starts_with("Where is order A-1001?"),
        "{:?}",
        trace.input
    );
    assert_eq!(
        trace.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert_eq!(trace_model(&batch.spans).as_deref(), Some("gpt-4o-mini"));
    assert_eq!((trace.tokens_input, trace.tokens_output), (84, 14));

    let chats = with_operation(&batch, "chat");
    assert_eq!(
        chats.len(),
        2,
        "one model call before the tool and one after"
    );
    assert_eq!(chats[0].model.as_deref(), Some("gpt-4o-mini"));
    assert_eq!(chats[0].provider.as_deref(), Some("openai"), "llm.provider");
    assert_eq!((chats[0].tokens_input, chats[0].tokens_output), (42, 7));
    assert!(
        chats[0]
            .input
            .as_deref()
            .unwrap()
            .contains("Where is order A-1001?")
    );

    let tool = tool_span(&batch);
    assert_eq!(tool.name, "get_order_status");
    assert!(
        tool.input
            .as_deref()
            .unwrap()
            .contains("\"orderId\": \"A-1001\""),
        "{:?}",
        tool.input
    );
    assert_eq!(
        tool.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert!(tool.parent_span_id.is_some());
}

#[test]
fn pydantic_ai_export_reads_conversation_id_and_genai_tool_attributes() {
    let batch = protobuf(include_bytes!("fixtures/pydantic-ai.pb"));
    let trace = trace(&batch);
    assert_identity(trace);
    assert_eq!(
        trace.session_id.as_deref(),
        Some("demo-session-1"),
        "gen_ai.conversation.id"
    );
    assert_eq!(trace.input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        trace.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert_eq!(trace_model(&batch.spans).as_deref(), Some("gpt-4o-mini"));
    assert_eq!((trace.tokens_input, trace.tokens_output), (84, 14));

    let chats = with_operation(&batch, "chat");
    assert_eq!(chats.len(), 2);
    assert_eq!(chats[0].provider.as_deref(), Some("openai"));
    assert_eq!(chats[0].input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        chats[1].output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );

    let tool = tool_span(&batch);
    assert_eq!(tool.name, "get_order_status");
    assert_eq!(tool.input.as_deref(), Some(r#"{"orderId":"A-1001"}"#));
    assert_eq!(
        tool.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    let parent = by_id(
        &batch,
        tool.parent_span_id.as_deref().expect("a parent span"),
    );
    assert_eq!(parent.operation.as_deref(), Some("invoke_agent"));
}

#[test]
fn vercel_ai_sdk_export_reads_ai_usage_prompt_and_tool_call_attributes() {
    let batch = json(include_str!("fixtures/vercel-ai-sdk.json"));
    let trace = trace(&batch);
    assert_identity(trace);
    assert_eq!(trace.input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        trace.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert_eq!(trace_model(&batch.spans).as_deref(), Some("gpt-4o-mini"));
    assert_eq!((trace.tokens_input, trace.tokens_output), (84, 14));

    let root = root(&batch);
    assert_eq!(root.name, "ai.generateText");
    // The root `ai.generateText` span also reports usage, on top of its two model calls; the
    // totals below use the leaf-most usage, so only the model calls count.
    let calls: Vec<&SpanRow> = with_operation(&batch, "chat")
        .into_iter()
        .filter(|span| span.name == "ai.generateText.doGenerate")
        .collect();
    assert_eq!(calls.len(), 2);
    assert_eq!(calls[0].provider.as_deref(), Some("openai.responses"));
    assert_eq!(calls[0].input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        calls[1].output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );

    let tool = tool_span(&batch);
    assert_eq!(tool.name, "get_order_status");
    assert_eq!(tool.input.as_deref(), Some(r#"{"orderId":"A-1001"}"#));
    assert_eq!(
        tool.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    let parent = by_id(
        &batch,
        tool.parent_span_id.as_deref().expect("a parent span"),
    );
    assert_eq!(parent.name, "ai.generateText");
    assert_eq!(parent.span_id, root.span_id);
}

#[test]
fn vercel_ai_sdk_7_export_reads_genai_names_and_resource_identity() {
    let batch = json(include_str!("fixtures/vercel-ai-sdk-7.json"));
    let trace = trace(&batch);
    assert_identity(trace);
    assert_eq!(trace.input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        trace.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );
    assert_eq!(trace_model(&batch.spans).as_deref(), Some("gpt-4o-mini"));
    assert_eq!((trace.tokens_input, trace.tokens_output), (84, 14));

    let root = root(&batch);
    assert_eq!(root.name, "invoke_agent gpt-4o-mini");
    assert_eq!(root.operation.as_deref(), Some("invoke_agent"));
    let chats = with_operation(&batch, "chat");
    assert_eq!(chats.len(), 2);
    assert_eq!(chats[0].provider.as_deref(), Some("openai"));
    assert_eq!(chats[0].input.as_deref(), Some("Where is order A-1001?"));
    assert_eq!(
        chats[1].output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow.")
    );

    let tool = tool_span(&batch);
    assert_eq!(tool.name, "get_order_status");
    assert_eq!(tool.input.as_deref(), Some(r#"{"orderId":"A-1001"}"#));
    assert_eq!(
        tool.output.as_deref(),
        Some("Order A-1001 has shipped and will arrive tomorrow."),
        "the GenAI tool result is a quoted JSON string"
    );
    let step = by_id(
        &batch,
        tool.parent_span_id.as_deref().expect("a parent span"),
    );
    assert_eq!(step.name, "step 1");
    assert_eq!(step.parent_span_id.as_deref(), Some(root.span_id.as_str()));
}

#[test]
fn no_fixture_carries_the_recording_machine() {
    let directory = concat!(env!("CARGO_MANIFEST_DIR"), "/tests/fixtures");
    let mut checked = 0;
    for entry in std::fs::read_dir(directory).expect("the fixtures directory") {
        let path = entry.expect("a fixture entry").path();
        if !path.is_file() {
            continue;
        }
        let bytes = std::fs::read(&path).expect("a readable fixture");
        let text = String::from_utf8_lossy(&bytes);
        for needle in ["host.", "process.", "/home/", "os.version"] {
            assert!(
                !text.contains(needle),
                "{} carries {needle}; scrub it in the capture tool",
                path.display()
            );
        }
        checked += 1;
    }
    assert!(checked >= 7, "every recorded framework is present");
}

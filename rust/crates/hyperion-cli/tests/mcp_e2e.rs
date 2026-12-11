#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! The MCP server end to end: a real server (the same composition `hyperion serve` runs) on a
//! fresh test database, spoken to over streamable HTTP with scripted JSON-RPC — `initialize`,
//! `tools/list`, `tools/call` for trace and overview reads, a score an ingest key may post, writes
//! a read-only key must refuse, and a cookie-only request refused at the door.
use std::collections::BTreeSet;
use std::time::Duration;

use hyperion_api::ApiConfig;
use hyperion_cli::serve;
use hyperion_db::testing::TestDb;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;

/// Every tool the brief names; `tools/list` must advertise exactly these.
const TOOL_NAMES: [&str; 34] = [
    "list_traces",
    "get_trace",
    "list_sessions",
    "get_session",
    "list_targets",
    "list_suites",
    "get_suite_source",
    "list_runs",
    "get_run",
    "compare_runs",
    "list_prompts",
    "get_prompt",
    "list_datasets",
    "list_run_trials",
    "get_overview",
    "list_alerts",
    "list_judges",
    "get_redteam_catalog",
    "list_redteam_scans",
    "get_redteam_scan",
    "put_suite_source",
    "start_run",
    "run_gate",
    "trace_to_case",
    "create_prompt_version",
    "set_prompt_label",
    "add_dataset_items",
    "cancel_run",
    "add_feedback",
    "add_scores",
    "start_redteam_scan",
    "publish_target_version",
    "replay_trace",
    "run_playground",
];

fn api_config() -> ApiConfig {
    ApiConfig {
        database_url: String::new(),
        listen: "127.0.0.1:0".parse().unwrap(),
        public_url: None,
        encryption_key: vec![7_u8; 32],
        open_signup: true,
        trust_proxy: false,
        cookie_secure: false,
        web_dir: None,
        embed_dir: None,
        max_body_bytes: 10 * 1024 * 1024,
        max_guard_text_bytes: 65_536,
        allow_insecure_webhooks: false,
        allow_private_networks: false,
        alerts: hyperion_providers::AlertEndpoints::default(),
    }
}

/// A bare HTTP client that keeps the session cookie the API sets and may send an API key instead.
struct Api {
    base: String,
    http: reqwest::Client,
    session: Option<String>,
}

impl Api {
    fn new(base: String) -> Self {
        Self {
            base,
            http: reqwest::Client::new(),
            session: None,
        }
    }

    async fn call(
        &mut self,
        verb: &str,
        path: &str,
        body: Option<Value>,
        bearer: Option<&str>,
    ) -> (u16, Value) {
        let method = reqwest::Method::from_bytes(verb.as_bytes()).unwrap();
        let mut request = self.http.request(method, format!("{}{path}", self.base));
        if let Some(session) = &self.session {
            request = request.header("cookie", format!("hyperion_session={session}"));
        }
        if let Some(bearer) = bearer {
            request = request.header("authorization", format!("Bearer {bearer}"));
        }
        if verb != "GET" {
            request = request.header("x-requested-with", "hyperion");
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        if let Some(cookie) = response
            .headers()
            .get("set-cookie")
            .and_then(|value| value.to_str().ok())
            && let Some((name, value)) =
                cookie.split(';').next().unwrap_or_default().split_once('=')
            && name == "hyperion_session"
        {
            self.session = Some(value.to_owned());
        }
        let text = response.text().await.unwrap();
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or_else(|_| panic!("response is not JSON: {text}"))
        };
        (status, body)
    }

    async fn get(&mut self, path: &str, bearer: Option<&str>) -> (u16, Value) {
        self.call("GET", path, None, bearer).await
    }

    async fn post(&mut self, path: &str, body: Value, bearer: Option<&str>) -> (u16, Value) {
        self.call("POST", path, Some(body), bearer).await
    }

    /// A POST with a cookie and no Authorization: the call `hyperion mcp` never makes.
    async fn put(&mut self, path: &str, body: &str, bearer: Option<&str>) -> (u16, Value) {
        let method = reqwest::Method::POST;
        let mut request = self
            .http
            .request(method, format!("{}{path}", self.base))
            .header("x-requested-with", "hyperion")
            .body(body.to_owned());
        if let Some(session) = &self.session {
            request = request.header("cookie", format!("hyperion_session={session}"));
        }
        if let Some(bearer) = bearer {
            request = request.header("authorization", format!("Bearer {bearer}"));
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let text = response.text().await.unwrap();
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or_else(|_| panic!("response is not JSON: {text}"))
        };
        (status, body)
    }
}

/// The JSON-RPC result of one streamable HTTP response, SSE or plain JSON.
fn rpc_body(text: &str, id: &Value) -> Value {
    if let Ok(body) = serde_json::from_str::<Value>(text) {
        return body;
    }
    let mut last: Option<Value> = None;
    for line in text.lines() {
        let Some(data) = line.strip_prefix("data:") else {
            continue;
        };
        if let Ok(message) = serde_json::from_str::<Value>(data.trim()) {
            if message.get("id") == Some(id) {
                return message;
            }
            last = Some(message);
        }
    }
    last.unwrap_or(Value::Null)
}

/// A scripted MCP client: ids, a session, and the key.
struct Mcp {
    base: String,
    http: reqwest::Client,
    key: String,
    session: Option<String>,
    next_id: u64,
}

impl Mcp {
    fn new(base: String, key: String) -> Self {
        Self {
            base,
            http: reqwest::Client::new(),
            key,
            session: None,
            next_id: 1,
        }
    }

    /// One JSON-RPC request, or a notification when `params` arrives with `notify`.
    async fn rpc(&mut self, method: &str, params: Value) -> (u16, Value) {
        let id = if method.starts_with("notifications/") {
            None
        } else {
            let id = self.next_id;
            self.next_id += 1;
            Some(id)
        };
        let mut body = serde_json::Map::new();
        body.insert("jsonrpc".to_owned(), Value::String("2.0".to_owned()));
        body.insert("method".to_owned(), Value::String(method.to_owned()));
        body.insert("params".to_owned(), params);
        if let Some(id) = id {
            body.insert("id".to_owned(), Value::from(id));
        }
        let mut request = self
            .http
            .post(format!("{}/v1/mcp", self.base))
            .header("content-type", "application/json")
            .header("accept", "application/json, text/event-stream")
            .header("authorization", format!("Bearer {}", self.key))
            .json(&Value::Object(body));
        if let Some(session) = &self.session {
            request = request.header("mcp-session-id", session);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        if let Some(session) = response
            .headers()
            .get("mcp-session-id")
            .and_then(|value| value.to_str().ok())
        {
            self.session = Some(session.to_owned());
        }
        let text = response.text().await.unwrap();
        let body = match id {
            Some(id) => rpc_body(&text, &Value::from(id)),
            None => Value::Null,
        };
        (status, body)
    }

    async fn call(&mut self, name: &str, arguments: Value) -> (u16, Value) {
        self.rpc("tools/call", json!({"name": name, "arguments": arguments}))
            .await
    }
}

fn tool_text(result: &Value) -> String {
    result["content"][0]["text"]
        .as_str()
        .unwrap_or_default()
        .to_owned()
}

fn attribute_string(key: &str, value: &str) -> Value {
    json!({"key": key, "value": {"stringValue": value}})
}

/// One trace, as the traces tests ingest it.
fn otlp_export(trace_id: &str) -> Value {
    let root = "1111111111111111";
    let start: u64 = 1_735_689_600_000_000_000;
    json!({
        "resourceSpans": [{
            "resource": {"attributes": [attribute_string("service.name", "support-bot")]},
            "scopeSpans": [{"spans": [
                {
                    "traceId": trace_id,
                    "spanId": root,
                    "name": "chat",
                    "startTimeUnixNano": start.to_string(),
                    "endTimeUnixNano": (start + 500_000_000).to_string(),
                    "attributes": [
                        attribute_string("hyperion.input", "How do I get a refund?"),
                        attribute_string("hyperion.output", "Ask within 30 days."),
                        attribute_string("gen_ai.request.model", "gpt-4o-mini"),
                    ],
                },
            ]}]
        }]
    })
}

#[tokio::test]
async fn mcp_over_streamable_http_reads_traces_and_refuses_writes() {
    let database = TestDb::new().await;
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = oneshot::channel::<()>();
    let instance = tokio::spawn(serve::run(
        database.db.clone(),
        api_config(),
        None,
        listener,
        async move {
            let _ = stopped.await;
        },
    ));

    {
        let mut api = Api::new(base.clone());
        // The composition migrates before it binds; readyz proves the socket serves.
        for _ in 0..50 {
            if api.get("/readyz", None).await.0 == 200 {
                break;
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }

        let (status, body) = api
            .post(
                "/v1/auth/signup",
                json!({"email": "dev@example.com", "name": "Dev", "password": "correct horse battery", "orgName": "Acme"}),
                None,
            )
            .await;
        assert_eq!(status, 201, "signup: {body}");
        let org_id = body["org"]["id"].as_str().unwrap().to_owned();

        let (status, body) = api
            .post(
                &format!("/v1/orgs/{org_id}/projects"),
                json!({"name": "Support bot"}),
                None,
            )
            .await;
        assert_eq!(status, 201, "project: {body}");
        let project_id = body["id"].as_str().unwrap().to_owned();
        let project = format!("/v1/projects/{project_id}");

        let (status, body) = api
            .post(
                &format!("{project}/api-keys"),
                json!({"name": "agent", "scopes": ["ingest", "read"]}),
                None,
            )
            .await;
        assert_eq!(status, 201, "api key: {body}");
        let key = body["secret"].as_str().unwrap().to_owned();
        assert!(key.starts_with("hyp_sk_"));

        let trace_hex = "0123456789abcdef0123456789abcdef";
        let (status, body) = api
            .post("/otlp/v1/traces", otlp_export(trace_hex), Some(&key))
            .await;
        assert_eq!(status, 200, "otlp: {body}");

        // The identity route answers with the key's project, which the tools fall back to.
        let (status, body) = api.get("/v1/identity", Some(&key)).await;
        assert_eq!(status, 200, "identity: {body}");
        assert_eq!(body["projectId"], project_id);

        let mut mcp = Mcp::new(base.clone(), key.clone());
        let (status, body) = mcp
            .rpc(
                "initialize",
                json!({
                    "protocolVersion": "2025-06-18",
                    "capabilities": {},
                    "clientInfo": {"name": "hyperion-mcp-e2e", "version": "1.0.0"},
                }),
            )
            .await;
        assert_eq!(status, 200, "initialize: {body}");
        assert_eq!(body["result"]["serverInfo"]["name"], "hyperion");
        assert!(mcp.session.is_some(), "session: {body}");

        let (status, _) = mcp.rpc("notifications/initialized", json!({})).await;
        assert_eq!(status, 202, "initialized");

        let (status, body) = mcp.rpc("tools/list", json!({})).await;
        assert_eq!(status, 200, "tools/list: {body}");
        let names: BTreeSet<String> = body["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|tool| tool["name"].as_str().unwrap().to_owned())
            .collect();
        let wanted: BTreeSet<String> = TOOL_NAMES.iter().map(|name| name.to_string()).collect();
        assert_eq!(names, wanted, "tools/list: {body}");

        let (status, body) = mcp.call("get_trace", json!({"traceId": trace_hex})).await;
        assert_eq!(status, 200, "get_trace: {body}");
        assert_eq!(body["result"]["isError"], false, "get_trace: {body}");
        let trace: Value = serde_json::from_str(&tool_text(&body["result"])).unwrap();
        assert_eq!(
            trace["spans"].as_array().unwrap().len(),
            1,
            "get_trace body: {trace}"
        );

        let (status, body) = mcp
            .call("list_traces", json!({"projectId": project_id}))
            .await;
        assert_eq!(status, 200, "list_traces: {body}");
        assert_eq!(body["result"]["isError"], false, "{body}");
        let page: Value = serde_json::from_str(&tool_text(&body["result"])).unwrap();
        assert_eq!(page["data"].as_array().unwrap().len(), 1, "{page}");

        let (status, body) = mcp.call("get_overview", json!({})).await;
        assert_eq!(status, 200, "get_overview: {body}");
        assert_eq!(body["result"]["isError"], false, "{body}");

        let (status, body) = mcp
            .call("get_redteam_catalog", json!({"locale": "id"}))
            .await;
        assert_eq!(status, 200, "get_redteam_catalog: {body}");
        assert_eq!(body["result"]["isError"], false, "{body}");
        let catalog: Value = serde_json::from_str(&tool_text(&body["result"])).unwrap();
        assert!(
            !catalog["plugins"].as_array().unwrap().is_empty(),
            "{catalog}"
        );

        // An ingest key may post scores, and the trace then carries them.
        let (status, body) = mcp
            .call(
                "add_scores",
                json!({"scores": [{"traceId": trace_hex, "metric": "groundedness", "value": 0.25, "reason": "No source cited"}]}),
            )
            .await;
        assert_eq!(status, 200, "add_scores: {body}");
        assert_eq!(body["result"]["isError"], false, "add_scores: {body}");
        let (_, body) = mcp.call("get_trace", json!({"traceId": trace_hex})).await;
        let trace: Value = serde_json::from_str(&tool_text(&body["result"])).unwrap();
        assert!(
            trace["scores"]
                .as_array()
                .unwrap()
                .iter()
                .any(|score| score["metric"] == "groundedness"),
            "get_trace after add_scores: {trace}"
        );

        // Feedback needs `write`, which this key lacks.
        let (status, body) = mcp
            .call("add_feedback", json!({"traceId": trace_hex, "value": -1}))
            .await;
        assert_eq!(status, 200, "add_feedback: {body}");
        assert_eq!(body["result"]["isError"], true, "{body}");
        assert!(
            tool_text(&body["result"]).contains("permission_denied"),
            "{body}"
        );

        // A read-only key cannot write, and the refusal is a tool error, not a protocol error.
        let (status, body) = mcp
            .call(
                "put_suite_source",
                json!({"key": "support-bot", "yaml": "version: 1\nkey: support-bot\nname: Support bot\ncases: []\n"}),
            )
            .await;
        assert_eq!(status, 200, "put_suite_source: {body}");
        assert_eq!(body["result"]["isError"], true, "{body}");
        assert!(
            tool_text(&body["result"]).contains("permission_denied"),
            "{body}"
        );

        // A session cookie cannot drive tools at all: 401 with the standard error body.
        api.session = Some("some-session-token".to_owned());
        let (status, body) = api.put("/v1/mcp", "{}", None).await;
        assert_eq!(status, 401, "cookie mcp: {body}");
        assert_eq!(body["error"]["code"], "unauthenticated", "{body}");
    }

    let _ = stop.send(());
    let _ = instance.await;
    database.drop_db().await;
}

/// The tool table and the docs must name the same tools.
#[test]
fn docs_name_every_tool() {
    const DOCUMENTATION: &str = include_str!("../../../../docs/mcp.md");
    for tool in hyperion_mcp::tools() {
        assert!(
            DOCUMENTATION.contains(&format!("`{}`", tool.name)),
            "docs/mcp.md must name `{}`",
            tool.name
        );
    }
    for name in TOOL_NAMES {
        assert!(
            hyperion_mcp::tools().iter().any(|tool| tool.name == name),
            "the server must advertise `{name}`"
        );
    }
}

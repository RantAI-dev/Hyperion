#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! End to end over a real socket: the composition `hyperion serve --with-worker` runs, one fresh
//! test database, and the routes a person walks through from the first sign-up to a gated run and
//! an ingested trace. Every request goes through the HTTP router; nothing calls a repository
//! directly, and the run is executed by the worker in the same process.
use std::time::Duration;

use hyperion_api::ApiConfig;
use hyperion_cli::serve;
use hyperion_db::testing::TestDb;
use hyperion_worker::WorkerConfig;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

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

    async fn get(&mut self, path: &str) -> (u16, Value) {
        self.call("GET", path, None, None).await
    }

    async fn post(&mut self, path: &str, body: Value) -> (u16, Value) {
        self.call("POST", path, Some(body), None).await
    }

    async fn post_as(&mut self, path: &str, bearer: &str, body: Value) -> (u16, Value) {
        self.call("POST", path, Some(body), Some(bearer)).await
    }

    /// Status, content type and body of a route that does not answer JSON, such as a report.
    async fn get_text(&mut self, path: &str) -> (u16, Option<String>, String) {
        self.call_raw("GET", path, None, None).await
    }

    async fn call(
        &mut self,
        verb: &str,
        path: &str,
        body: Option<Value>,
        bearer: Option<&str>,
    ) -> (u16, Value) {
        let (status, _, text) = self.call_raw(verb, path, body, bearer).await;
        let body = if text.is_empty() {
            Value::Null
        } else {
            serde_json::from_str(&text).unwrap_or_else(|_| panic!("response is not JSON: {text}"))
        };
        (status, body)
    }

    /// One request. `bearer` wins over the session cookie, which is how the API resolves a caller.
    async fn call_raw(
        &mut self,
        verb: &str,
        path: &str,
        body: Option<Value>,
        bearer: Option<&str>,
    ) -> (u16, Option<String>, String) {
        let method = reqwest::Method::from_bytes(verb.as_bytes()).unwrap();
        let mut request = self.http.request(method, format!("{}{path}", self.base));
        if let Some(session) = &self.session {
            request = request.header("cookie", format!("hyperion_session={session}"));
        }
        if let Some(bearer) = bearer {
            request = request.header("authorization", format!("Bearer {bearer}"));
        }
        // The API refuses a session-credentialled mutation without this header, the CSRF guard.
        if verb != "GET" {
            request = request.header("x-requested-with", "hyperion");
        }
        if let Some(body) = body {
            request = request.json(&body);
        }
        let response = request.send().await.unwrap();
        let status = response.status().as_u16();
        let content_type = response
            .headers()
            .get("content-type")
            .and_then(|value| value.to_str().ok())
            .map(str::to_owned);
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
        (status, content_type, text)
    }
}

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

fn attribute_string(key: &str, value: &str) -> Value {
    json!({"key": key, "value": {"stringValue": value}})
}

fn attribute_int(key: &str, value: i64) -> Value {
    json!({"key": key, "value": {"intValue": value.to_string()}})
}

/// One trace with a root span and a child that carries the GenAI token usage.
fn otlp_export(trace_id: &str) -> Value {
    let root = "1111111111111111";
    let child = "2222222222222222";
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
                {
                    "traceId": trace_id,
                    "spanId": child,
                    "parentSpanId": root,
                    "name": "llm-call",
                    "startTimeUnixNano": (start + 10_000_000).to_string(),
                    "endTimeUnixNano": (start + 400_000_000).to_string(),
                    "attributes": [
                        attribute_string("gen_ai.request.model", "gpt-4o-mini"),
                        attribute_int("gen_ai.usage.input_tokens", 5),
                        attribute_int("gen_ai.usage.output_tokens", 7),
                    ],
                },
            ]}]
        }]
    })
}

#[tokio::test]
async fn serve_with_worker_runs_gates_and_ingests_end_to_end() {
    let database = TestDb::new().await;
    let target = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/agent"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "output": "You can ask for a refund within 30 days.",
            "model": "gpt-4o-mini",
            "usage": {"input": 9, "output": 12},
        })))
        .mount(&target)
        .await;

    // Bound here so the test knows the port before the server owns it; this is the same
    // composition `hyperion serve --with-worker` calls.
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let (stop, stopped) = oneshot::channel::<()>();
    // `WorkerConfig::for_test` carries no database URL: the composition shares the server's pools
    // with the worker, so both halves are talking to this one test database.
    let instance = tokio::spawn(serve::run(
        database.db.clone(),
        api_config(),
        Some(WorkerConfig::for_test(String::new())),
        listener,
        async move {
            let _ = stopped.await;
        },
    ));

    {
        let mut api = Api::new(base);

        // Readiness first: it proves the socket serves and Postgres is reachable.
        let (status, body) = api.get("/readyz").await;
        assert_eq!(status, 200, "readyz: {body}");

        let (status, body) = api
            .post(
                "/v1/auth/signup",
                json!({
                    "email": "dev@example.com",
                    "name": "Dev",
                    "password": "correct horse battery",
                    "orgName": "Acme",
                }),
            )
            .await;
        assert_eq!(status, 201, "signup: {body}");
        let org_id = body["org"]["id"].as_str().unwrap().to_owned();

        let (status, body) = api
            .post(
                &format!("/v1/orgs/{org_id}/projects"),
                json!({"name": "Support bot"}),
            )
            .await;
        assert_eq!(status, 201, "project: {body}");
        let project_id = body["id"].as_str().unwrap().to_owned();
        let project = format!("/v1/projects/{project_id}");

        let (status, body) = api
            .post(
                &format!("{project}/api-keys"),
                json!({"name": "ci", "scopes": ["ingest", "read", "write"]}),
            )
            .await;
        assert_eq!(status, 201, "api key: {body}");
        let secret = body["secret"].as_str().unwrap().to_owned();
        assert!(
            secret.starts_with("hyp_sk_"),
            "a key the SDK can send: {secret}"
        );
        assert_eq!(body["apiKey"]["scopes"][0], "ingest");

        let (status, body) = api
            .post(
                &format!("{project}/targets"),
                json!({
                    "key": "support-bot",
                    "name": "Support bot",
                    "kind": "http",
                    "config": {
                        "method": "POST",
                        "url": format!("{}/agent", target.uri()),
                        "body": {"input": "{{ input }}"},
                        "response": {
                            "text": "/output",
                            "model": "/model",
                        },
                    },
                }),
            )
            .await;
        assert_eq!(status, 201, "target: {body}");
        let target_id = body["id"].as_str().unwrap().to_owned();

        let (status, body) = api
            .post(
                &format!("{project}/targets/support-bot/versions"),
                json!({"label": "v1"}),
            )
            .await;
        assert_eq!(status, 201, "target version: {body}");
        assert_eq!(body["version"]["version"], 1);

        let (status, body) = api
            .post(
                &format!("{project}/suites"),
                json!({
                    "key": "support-bot",
                    "name": "Support bot",
                    "level": "agent",
                    "targetId": target_id,
                }),
            )
            .await;
        assert_eq!(status, 201, "suite: {body}");
        let suite_id = body["id"].as_str().unwrap().to_owned();

        for (key, input, value) in [
            ("refund-policy", "How do I get a refund?", "refund"),
            (
                "shipping-policy",
                "How long does shipping take?",
                "shipping",
            ),
        ] {
            let (status, body) = api
                .post(
                    &format!("{project}/suites/{suite_id}/cases"),
                    json!({
                        "spec": {
                            "key": key,
                            "input": input,
                            "assert": [{"type": "contains", "value": value}],
                        },
                    }),
                )
                .await;
            assert_eq!(status, 201, "case {key}: {body}");
        }

        let (status, body) = api.get(&format!("{project}/suites/{suite_id}/cases")).await;
        assert_eq!(status, 200, "cases: {body}");
        assert_eq!(body["data"].as_array().unwrap().len(), 2, "{body}");

        // ---- A run, executed by the worker in this process -------------------------------
        let (status, created) = api
            .post(
                &format!("{project}/runs"),
                json!({"suiteId": suite_id, "targetId": target_id, "trials": 1}),
            )
            .await;
        assert_eq!(status, 202, "run: {created}");
        let run_id = created["id"].as_str().unwrap().to_owned();

        let mut run = created;
        let deadline = tokio::time::Instant::now() + Duration::from_secs(30);
        while !matches!(
            run["status"].as_str(),
            Some("succeeded" | "failed" | "cancelled")
        ) {
            assert!(
                tokio::time::Instant::now() < deadline,
                "the run did not finish within 30 s: {run}"
            );
            tokio::time::sleep(Duration::from_millis(200)).await;
            let (status, body) = api.get(&format!("{project}/runs/{run_id}")).await;
            assert_eq!(status, 200, "run poll: {body}");
            run = body;
        }
        assert_eq!(run["status"], "succeeded", "run: {run}");
        assert_eq!(run["summary"]["cases"], 2, "summary: {run}");
        assert_eq!(run["summary"]["casesPassed"], 1, "summary: {run}");
        assert_eq!(run["summary"]["trials"], 2, "summary: {run}");
        assert_eq!(run["summary"]["trialsPassed"], 1, "summary: {run}");

        let (status, body) = api.get(&format!("{project}/runs/{run_id}/trials")).await;
        assert_eq!(status, 200, "trials: {body}");
        let trials = body["data"].as_array().unwrap();
        assert_eq!(trials.len(), 2, "one trial per case: {body}");
        let passed: Vec<&Value> = trials
            .iter()
            .filter(|trial| trial["isPassed"] == true)
            .collect();
        assert_eq!(passed.len(), 1, "one case passes: {body}");

        let (status, content_type, html) = api
            .get_text(&format!("{project}/runs/{run_id}/report.html"))
            .await;
        assert_eq!(status, 200, "report: {html}");
        assert_eq!(content_type.as_deref(), Some("text/html; charset=utf-8"));
        assert!(html.contains("<html"), "a rendered report: {html}");

        // 0.5 of the trials pass: the floor of 0.4 holds, the floor of 0.9 does not.
        let (status, body) = api
            .post(
                &format!("{project}/gate"),
                json!({"runId": run_id, "gate": {"minPassRate": 0.4}}),
            )
            .await;
        assert_eq!(status, 200, "gate 0.4: {body}");
        assert_eq!(body["isPassed"], true, "gate 0.4: {body}");

        let (status, body) = api
            .post(
                &format!("{project}/gate"),
                json!({"runId": run_id, "gate": {"minPassRate": 0.9}}),
            )
            .await;
        assert_eq!(status, 200, "gate 0.9: {body}");
        assert_eq!(body["isPassed"], false, "gate 0.9: {body}");
        assert!(
            !body["reasons"].as_array().unwrap().is_empty(),
            "a failed gate says why: {body}"
        );

        // ---- Traces from an exporter -----------------------------------------------------
        let trace_id = "aabbccddeeff00112233445566778899";
        let (status, body) = api
            .post_as("/otlp/v1/traces", &secret, otlp_export(trace_id))
            .await;
        assert_eq!(status, 200, "otlp: {body}");

        let (status, body) = api.get(&format!("{project}/traces")).await;
        assert_eq!(status, 200, "traces: {body}");
        let traces = body["data"].as_array().unwrap();
        assert_eq!(traces.len(), 1, "one trace: {body}");
        assert_eq!(traces[0]["traceId"], trace_id);
        assert_eq!(traces[0]["spanCount"], 2);
        // The child span carries the usage, so the trace totals are theirs.
        assert_eq!(traces[0]["tokensInput"], 5);
        assert_eq!(traces[0]["tokensOutput"], 7);
    }

    // Drop the HTTP client first so no idle keep-alive connection delays the graceful shutdown.
    let _ = stop.send(());
    let result = instance.await.unwrap();
    assert!(result.is_ok(), "the instance stopped cleanly: {result:?}");
    database.drop_db().await;
}

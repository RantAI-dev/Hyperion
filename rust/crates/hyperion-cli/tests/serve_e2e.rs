#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::indexing_slicing,
    clippy::panic,
    reason = "tests"
)]
//! End to end over a real socket: the composition `hyperion serve --with-worker` runs, one fresh
//! test database, and the routes a person walks through to get a target, a suite and a project API
//! key. Every request goes through the HTTP router; nothing calls a repository directly.
//!
//! The run, gate and OTLP routes arrive with the runs slice (M2-b); this file grows those steps
//! then.
use hyperion_api::ApiConfig;
use hyperion_cli::serve;
use hyperion_db::testing::TestDb;
use hyperion_worker::WorkerConfig;
use serde_json::{Value, json};
use tokio::net::TcpListener;
use tokio::sync::oneshot;
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

/// A bare HTTP client that keeps the session cookie the API sets.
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
        self.send(false, "GET", path, None).await
    }

    async fn post(&mut self, path: &str, body: Value) -> (u16, Value) {
        self.send(true, "POST", path, Some(body)).await
    }

    async fn send(
        &mut self,
        mutating: bool,
        verb: &str,
        path: &str,
        body: Option<Value>,
    ) -> (u16, Value) {
        let method = reqwest::Method::from_bytes(verb.as_bytes()).unwrap();
        let mut request = self.http.request(method, format!("{}{path}", self.base));
        if let Some(session) = &self.session {
            request = request.header("cookie", format!("hyperion_session={session}"));
        }
        // The API refuses a session-credentialled mutation without this header, the CSRF guard.
        if mutating {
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
        allow_insecure_webhooks: false,
        allow_private_networks: false,
    }
}

#[tokio::test]
async fn serve_with_worker_signs_up_and_creates_a_target_suite_and_key() {
    let database = TestDb::new().await;
    let target = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/agent"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "output": "You can ask for a refund within 30 days.",
            "usage": {"input_tokens": 9, "output_tokens": 12},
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
        let secret = body["secret"].as_str().unwrap();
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
                        "response": {"text": "/output"},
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

        for (key, value) in [("refund-policy", "refund"), ("shipping-policy", "shipping")] {
            let (status, body) = api
                .post(
                    &format!("{project}/suites/{suite_id}/cases"),
                    json!({
                        "spec": {
                            "key": key,
                            "input": "How do I get a refund?",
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
    }

    // Drop the HTTP client first so no idle keep-alive connection delays the graceful shutdown.
    let _ = stop.send(());
    let result = instance.await.unwrap();
    assert!(result.is_ok(), "the instance stopped cleanly: {result:?}");
    database.drop_db().await;
}

//! Shared harness for the API tests: one database per test, the router built over it, and a small
//! HTTP client that never starts a socket.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    dead_code,
    reason = "tests"
)]

use axum::Router;
use axum::body::Body;
use axum::http::{HeaderMap, Method, Request, StatusCode, header};
use http_body_util::BodyExt;
use hyperion_api::{ApiConfig, AppState, router};
use hyperion_db::testing::TestDb;
use serde_json::Value;
use tower::ServiceExt;

/// How a request authenticates.
#[derive(Clone, Copy)]
pub enum Auth<'a> {
    None,
    Cookie(&'a str),
    Bearer(&'a str),
}

/// One response, with its body already read.
pub struct Reply {
    pub status: StatusCode,
    pub headers: HeaderMap,
    pub body: String,
}

impl Reply {
    #[must_use]
    pub fn json(&self) -> Value {
        serde_json::from_str(&self.body)
            .unwrap_or_else(|_| panic!("response is not JSON: {}", self.body))
    }

    /// `error.code`, or panics with the body for a test that expected an error.
    #[must_use]
    pub fn code(&self) -> String {
        self.json()
            .pointer("/error/code")
            .and_then(Value::as_str)
            .unwrap_or_else(|| panic!("no error.code in {}", self.body))
            .to_owned()
    }

    #[must_use]
    pub fn header(&self, name: header::HeaderName) -> Option<&str> {
        self.headers.get(name).and_then(|value| value.to_str().ok())
    }

    /// Asserts a `400 invalid_request` whose `errors[]` name exactly `fields`, in order.
    pub fn assert_invalid_fields(&self, fields: &[&str]) {
        assert_eq!(self.status, StatusCode::BAD_REQUEST, "{}", self.body);
        assert_eq!(self.code(), "invalid_request");
        let body = self.json();
        let actual: Vec<&str> = body
            .pointer("/error/errors")
            .and_then(Value::as_array)
            .map(|errors| {
                errors
                    .iter()
                    .filter_map(|error| error.get("field").and_then(Value::as_str))
                    .collect()
            })
            .unwrap_or_default();
        assert_eq!(actual, fields, "{}", self.body);
    }
}

/// A migrated database and the router on top of it.
pub struct TestApp {
    pub db: TestDb,
    pub router: Router,
}

impl TestApp {
    /// A fresh database; sign-up is open so a test can create two tenants.
    pub async fn new() -> Self {
        Self::with_open_signup(true).await
    }

    /// A fresh database with sign-up open or closed.
    pub async fn with_open_signup(open_signup: bool) -> Self {
        Self::with_dirs(open_signup, None, None).await
    }

    /// A fresh database that may reach loopback and other private addresses, for a local target.
    pub async fn with_private_networks() -> Self {
        Self::with_all(true, None, None, false, true, None).await
    }

    /// A fresh database for OpenID Connect tests: loopback is reachable, as a wiremock identity
    /// provider is on 127.0.0.1, and the public URL names the callback.
    pub async fn with_sso() -> Self {
        Self::with_all(
            true,
            None,
            None,
            false,
            true,
            Some("http://localhost:8080".to_owned()),
        )
        .await
    }

    /// A fresh database with optional directories for the web app and the embed script.
    pub async fn with_dirs(
        open_signup: bool,
        web_dir: Option<std::path::PathBuf>,
        embed_dir: Option<std::path::PathBuf>,
    ) -> Self {
        Self::with_all(open_signup, web_dir, embed_dir, false, false, None).await
    }

    /// A fresh database that believes a proxy sets `X-Forwarded-For`.
    pub async fn with_trust_proxy() -> Self {
        Self::with_all(true, None, None, true, false, None).await
    }

    /// A fresh database and the router on top of it, with every option set.
    pub async fn with_options(
        open_signup: bool,
        web_dir: Option<std::path::PathBuf>,
        embed_dir: Option<std::path::PathBuf>,
        trust_proxy: bool,
        allow_private_networks: bool,
    ) -> Self {
        Self::with_all(
            open_signup,
            web_dir,
            embed_dir,
            trust_proxy,
            allow_private_networks,
            None,
        )
        .await
    }

    /// A fresh database and the router on top of it, with every option set.
    pub async fn with_all(
        open_signup: bool,
        web_dir: Option<std::path::PathBuf>,
        embed_dir: Option<std::path::PathBuf>,
        trust_proxy: bool,
        allow_private_networks: bool,
        public_url: Option<String>,
    ) -> Self {
        Self::with_all_alert_endpoints(
            open_signup,
            web_dir,
            embed_dir,
            trust_proxy,
            allow_private_networks,
            public_url,
            hyperion_providers::AlertEndpoints::default(),
        )
        .await
    }

    /// A fresh database whose Slack and PagerDuty endpoints point at a local catcher, with private
    /// networks reachable so the catcher on loopback can answer.
    pub async fn with_alert_endpoints(alerts: hyperion_providers::AlertEndpoints) -> Self {
        Self::with_all_alert_endpoints(true, None, None, false, true, None, alerts).await
    }

    /// A fresh database and the router on top of it, with every option set.
    pub async fn with_all_alert_endpoints(
        open_signup: bool,
        web_dir: Option<std::path::PathBuf>,
        embed_dir: Option<std::path::PathBuf>,
        trust_proxy: bool,
        allow_private_networks: bool,
        public_url: Option<String>,
        alerts: hyperion_providers::AlertEndpoints,
    ) -> Self {
        let db = TestDb::new().await;
        let config = ApiConfig {
            database_url: String::new(),
            listen: "127.0.0.1:0".parse().unwrap(),
            public_url,
            encryption_key: vec![7_u8; 32],
            open_signup,
            trust_proxy,
            cookie_secure: false,
            web_dir,
            embed_dir,
            max_body_bytes: 10 * 1024 * 1024,
            max_guard_text_bytes: 65_536,
            allow_insecure_webhooks: false,
            allow_private_networks,
            alerts,
        };
        let state = AppState::new(db.db.clone(), config).unwrap();
        Self {
            db,
            router: router(state),
        }
    }

    pub async fn shutdown(self) {
        self.db.drop_db().await;
    }

    pub async fn send(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        auth: Auth<'_>,
    ) -> Reply {
        self.send_raw(method, path, body.map(|body| body.to_string()), auth, true)
            .await
    }

    pub async fn send_raw(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
        auth: Auth<'_>,
        csrf: bool,
    ) -> Reply {
        self.send_extra(method, path, body, auth, csrf, &[]).await
    }

    /// A request with extra headers, such as `Idempotency-Key`.
    pub async fn send_with(
        &self,
        method: Method,
        path: &str,
        body: Option<Value>,
        auth: Auth<'_>,
        extra: &[(&str, &str)],
    ) -> Reply {
        self.send_extra(
            method,
            path,
            body.map(|body| body.to_string()),
            auth,
            true,
            extra,
        )
        .await
    }

    /// A raw body with its own content type, for JSONL, CSV and other non-JSON imports.
    pub async fn send_typed(
        &self,
        method: Method,
        path: &str,
        body: String,
        content_type: &str,
        auth: Auth<'_>,
    ) -> Reply {
        let mut builder = Request::builder()
            .method(method.clone())
            .uri(path)
            .header(header::CONTENT_TYPE, content_type);
        match auth {
            Auth::None => {}
            Auth::Cookie(token) => {
                builder = builder.header(header::COOKIE, format!("hyperion_session={token}"));
            }
            Auth::Bearer(token) => {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
        }
        if method != Method::GET {
            builder = builder.header("x-requested-with", "hyperion");
        }
        let request = builder.body(Body::from(body)).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    /// A request whose body is bytes: OTLP protobuf, a gzip export, a YAML source.
    pub async fn send_bytes(
        &self,
        method: Method,
        path: &str,
        body: Vec<u8>,
        auth: Auth<'_>,
        extra: &[(&str, &str)],
    ) -> Reply {
        let mut builder = Request::builder().method(method.clone()).uri(path);
        for (name, value) in extra {
            builder = builder.header(*name, *value);
        }
        match auth {
            Auth::None => {}
            Auth::Cookie(token) => {
                builder = builder.header(header::COOKIE, format!("hyperion_session={token}"));
            }
            Auth::Bearer(token) => {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
        }
        if method != Method::GET {
            builder = builder.header("x-requested-with", "hyperion");
        }
        let request = builder.body(Body::from(body)).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    async fn send_extra(
        &self,
        method: Method,
        path: &str,
        body: Option<String>,
        auth: Auth<'_>,
        csrf: bool,
        extra: &[(&str, &str)],
    ) -> Reply {
        let mut builder = Request::builder().method(method.clone()).uri(path);
        if body.is_some() {
            builder = builder.header(header::CONTENT_TYPE, "application/json");
        }
        for (name, value) in extra {
            builder = builder.header(*name, *value);
        }
        match auth {
            Auth::None => {}
            Auth::Cookie(token) => {
                builder = builder.header(header::COOKIE, format!("hyperion_session={token}"));
            }
            Auth::Bearer(token) => {
                builder = builder.header(header::AUTHORIZATION, format!("Bearer {token}"));
            }
        }
        if csrf && method != Method::GET {
            builder = builder.header("x-requested-with", "hyperion");
        }
        let request = builder.body(Body::from(body.unwrap_or_default())).unwrap();
        let response = self.router.clone().oneshot(request).await.unwrap();
        let status = response.status();
        let headers = response.headers().clone();
        let bytes = response.into_body().collect().await.unwrap().to_bytes();
        Reply {
            status,
            headers,
            body: String::from_utf8_lossy(&bytes).into_owned(),
        }
    }

    pub async fn get(&self, path: &str, auth: Auth<'_>) -> Reply {
        self.send(Method::GET, path, None, auth).await
    }

    pub async fn post(&self, path: &str, body: Value, auth: Auth<'_>) -> Reply {
        self.send(Method::POST, path, Some(body), auth).await
    }

    pub async fn patch(&self, path: &str, body: Value, auth: Auth<'_>) -> Reply {
        self.send(Method::PATCH, path, Some(body), auth).await
    }

    pub async fn put(&self, path: &str, body: Value, auth: Auth<'_>) -> Reply {
        self.send(Method::PUT, path, Some(body), auth).await
    }

    pub async fn delete(&self, path: &str, auth: Auth<'_>) -> Reply {
        self.send(Method::DELETE, path, None, auth).await
    }

    /// Signs up, returning the session cookie and the response body.
    pub async fn signup(&self, email: &str, org: &str) -> (String, Value) {
        let reply = self
            .post(
                "/v1/auth/signup",
                serde_json::json!({
                    "email": email,
                    "name": "Test Person",
                    "password": "correct horse battery staple",
                    "orgName": org,
                }),
                Auth::None,
            )
            .await;
        assert_eq!(
            reply.status,
            StatusCode::CREATED,
            "signup failed: {}",
            reply.body
        );
        let cookie = cookie_of(&reply);
        (cookie, reply.json())
    }

    /// Signs in, returning the session cookie.
    pub async fn login(&self, email: &str, password: &str) -> Reply {
        self.post(
            "/v1/auth/login",
            serde_json::json!({"email": email, "password": password}),
            Auth::None,
        )
        .await
    }

    /// Creates a project in an org and returns its id.
    pub async fn create_project(&self, cookie: &str, org_id: &str, name: &str) -> String {
        let reply = self
            .post(
                &format!("/v1/orgs/{org_id}/projects"),
                serde_json::json!({"name": name}),
                Auth::Cookie(cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        id_of(&reply.json(), "/id")
    }

    /// Creates a target in a project and returns its id.
    pub async fn create_target(&self, cookie: &str, project_id: &str, key: &str) -> String {
        let reply = self
            .post(
                &format!("/v1/projects/{project_id}/targets"),
                serde_json::json!({
                    "key": key,
                    "name": key,
                    "kind": "http",
                    "config": {"url": "https://example.com/agent"},
                }),
                Auth::Cookie(cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        id_of(&reply.json(), "/id")
    }

    /// Creates a suite in a project and returns its id.
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per field a test suite sets"
    )]
    pub async fn create_suite(
        &self,
        cookie: &str,
        project_id: &str,
        key: &str,
        level: &str,
        target_id: Option<&str>,
        triggers: &[&str],
        parent_suite_id: Option<&str>,
    ) -> String {
        let reply = self
            .post(
                &format!("/v1/projects/{project_id}/suites"),
                serde_json::json!({
                    "key": key,
                    "name": key,
                    "level": level,
                    "targetId": target_id,
                    "parentSuiteId": parent_suite_id,
                    "triggers": triggers,
                }),
                Auth::Cookie(cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        id_of(&reply.json(), "/id")
    }

    /// Creates a project API key and returns the one-time secret.
    pub async fn create_api_key(&self, cookie: &str, project_id: &str, scopes: &[&str]) -> String {
        let reply = self
            .post(
                &format!("/v1/projects/{project_id}/api-keys"),
                serde_json::json!({"name": "test", "scopes": scopes}),
                Auth::Cookie(cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.json()["secret"].as_str().unwrap().to_owned()
    }

    /// Creates an org-level API key and returns the one-time secret.
    pub async fn create_org_api_key(&self, cookie: &str, org_id: &str, scopes: &[&str]) -> String {
        let reply = self
            .post(
                &format!("/v1/orgs/{org_id}/api-keys"),
                serde_json::json!({"name": "test", "scopes": scopes}),
                Auth::Cookie(cookie),
            )
            .await;
        assert_eq!(reply.status, StatusCode::CREATED, "{}", reply.body);
        reply.json()["secret"].as_str().unwrap().to_owned()
    }

    /// A tenant transaction, for a test that stores a finished run without a worker.
    pub async fn tenant(&self, org_id: &str) -> hyperion_db::Tx {
        let org_id = uuid::Uuid::parse_str(org_id).unwrap();
        self.db.db.tenant(org_id).await.unwrap()
    }

    /// Stores one trial of a run, with one score, as the worker would.
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per trial field a test wants to set"
    )]
    pub async fn add_trial(
        &self,
        org_id: &str,
        project_id: &str,
        run_id: &str,
        case_key: &str,
        index: u32,
        is_passed: bool,
        output_text: &str,
        latency_ms: i64,
    ) -> String {
        let org_id = uuid::Uuid::parse_str(org_id).unwrap();
        let project_id = uuid::Uuid::parse_str(project_id).unwrap();
        let run_id = uuid::Uuid::parse_str(run_id).unwrap();
        let output = hyperion_core::TargetOutput {
            text: output_text.to_owned(),
            latency_ms: u64::try_from(latency_ms).unwrap_or_default(),
            ..hyperion_core::TargetOutput::default()
        };
        let score = hyperion_core::Score {
            metric: "contains".to_owned(),
            value: if is_passed { 1.0 } else { 0.0 },
            is_passed,
            source: hyperion_core::ScoreSource::Rule,
            // The report renders a failed score's reason; using the output text here proves the
            // renderer escapes trial text even when it contains markup.
            reason: (!is_passed).then(|| output_text.to_owned()),
            cost_micro_usd: Some(hyperion_core::MicroUsd(0)),
            assertion: serde_json::Value::Null,
        };
        let mut tx = self.db.db.tenant(org_id).await.unwrap();
        let trial = hyperion_db::repo::trials::insert(
            &mut tx,
            hyperion_db::repo::trials::NewTrial {
                org_id,
                project_id,
                run_id,
                case_key,
                index,
                output: Some(&output),
                is_passed,
                error: None,
                latency_ms: Some(latency_ms),
                cost_micro_usd: Some(10),
                judge_cost_micro_usd: Some(0),
                trace_id: None,
                judge_id: None,
                scores: std::slice::from_ref(&score),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        trial.id.to_string()
    }

    /// Stores one trial of a run whose score came from a judge template assertion, with the
    /// assertion snapshot the worker records so the template version survives the round trip.
    #[allow(
        clippy::too_many_arguments,
        reason = "one argument per trial field a test wants to set"
    )]
    pub async fn add_template_trial(
        &self,
        org_id: &str,
        project_id: &str,
        run_id: &str,
        case_key: &str,
        index: u32,
        is_passed: bool,
        metric: &str,
        template: &str,
        version: u32,
    ) -> String {
        let org_id = uuid::Uuid::parse_str(org_id).unwrap();
        let project_id = uuid::Uuid::parse_str(project_id).unwrap();
        let run_id = uuid::Uuid::parse_str(run_id).unwrap();
        let output = hyperion_core::TargetOutput {
            text: "answer".to_owned(),
            latency_ms: 3,
            ..hyperion_core::TargetOutput::default()
        };
        let score = hyperion_core::Score {
            metric: metric.to_owned(),
            value: if is_passed { 1.0 } else { 0.0 },
            is_passed,
            source: hyperion_core::ScoreSource::Judge,
            reason: None,
            cost_micro_usd: Some(hyperion_core::MicroUsd(0)),
            assertion: serde_json::json!({
                "type": "template", "template": template, "version": version, "language": "en",
            }),
        };
        let mut tx = self.db.db.tenant(org_id).await.unwrap();
        let trial = hyperion_db::repo::trials::insert(
            &mut tx,
            hyperion_db::repo::trials::NewTrial {
                org_id,
                project_id,
                run_id,
                case_key,
                index,
                output: Some(&output),
                is_passed,
                error: None,
                latency_ms: Some(3),
                cost_micro_usd: Some(10),
                judge_cost_micro_usd: Some(0),
                trace_id: None,
                judge_id: None,
                scores: std::slice::from_ref(&score),
            },
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
        trial.id.to_string()
    }

    /// Finishes a queued run with a summary, the way the worker records it.
    pub async fn finish_run(
        &self,
        org_id: &str,
        run_id: &str,
        summary: &hyperion_core::RunSummary,
        comparison: Option<Value>,
        gate: Option<Value>,
    ) {
        let org_id = uuid::Uuid::parse_str(org_id).unwrap();
        let run_id = uuid::Uuid::parse_str(run_id).unwrap();
        let mut tx = self.db.db.tenant(org_id).await.unwrap();
        hyperion_db::repo::runs::finish(
            &mut tx,
            org_id,
            run_id,
            hyperion_core::RunStatus::Succeeded,
            Some(summary),
            gate.as_ref(),
            comparison.as_ref(),
            None,
        )
        .await
        .unwrap();
        tx.commit().await.unwrap();
    }
}

/// A run summary with every field a test needs to set; the rest is consistent with it.
#[must_use]
pub fn summary(pass_rate: f64, cases: u32, trials: u32) -> hyperion_core::RunSummary {
    let passed = (pass_rate * f64::from(trials))
        .round()
        .clamp(0.0, f64::from(trials)) as u32;
    hyperion_core::RunSummary {
        cases,
        cases_passed: cases,
        trials,
        trials_passed: passed.min(trials),
        pass_rate,
        ci_low: pass_rate,
        ci_high: pass_rate,
        errors: 0,
        cost_micro_usd: Some(hyperion_core::MicroUsd(20)),
        is_cost_partial: false,
        latency_p50_ms: 10,
        latency_p95_ms: 10,
        metric_means: Vec::new(),
        template_versions: Vec::new(),
    }
}

#[must_use]
pub fn id_of(body: &Value, pointer: &str) -> String {
    body.pointer(pointer)
        .and_then(Value::as_str)
        .unwrap_or_else(|| panic!("no id at {pointer} in {body}"))
        .to_owned()
}

#[must_use]
pub fn cookie_of(reply: &Reply) -> String {
    let header = reply
        .headers
        .get(header::SET_COOKIE)
        .and_then(|value| value.to_str().ok())
        .unwrap_or_else(|| panic!("no Set-Cookie on {}", reply.body));
    let pair = header.split(';').next().unwrap();
    pair.split_once('=')
        .map(|(_, value)| value.to_owned())
        .unwrap_or_else(|| panic!("malformed cookie: {header}"))
}

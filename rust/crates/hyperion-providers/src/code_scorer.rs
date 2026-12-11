//! Code scorers: assertions that run user code outside Hyperion.
//!
//! The `http` kind POSTs the trial to the scorer's URL; the `script` kind is the CLI's local
//! side ([`crate::code_scorer::CodeScorer`] implemented once in `hyperion-cli`). Both answer
//! `{score, isPassed?, reason?}`; a bad answer is an `Err` whose text names what went wrong and
//! becomes the failed score's reason, never a run failure. Secret values live only in the built
//! scorer's map and never reach a log, a cache key or an error.
use std::collections::{BTreeMap, BTreeSet};

use hyperion_core::{Assertion, AssertionKind, TargetOutput};
use serde_json::Value;

use crate::error::ProviderError;
use crate::http_client::{EgressPolicy, Runner};
use crate::template::{SecretResolver, render_str, resolve_secrets, scan_secret_names};

/// The largest scorer answer accepted, matching the suite contract.
pub const MAX_SCORER_ANSWER_BYTES: usize = 64 * 1024;

/// Everything a code scorer sees for one trial, as the suite contract defines it.
#[derive(Debug, Clone)]
pub struct CodeRequest {
    pub assertion: Assertion,
    pub case_key: String,
    /// The case's input as stored: text, or the message list.
    pub input: Value,
    /// The trial's output, as stored.
    pub output: TargetOutput,
    pub expected: Option<String>,
    /// The effective context: the target's retrieved context, or the case's when it reported none.
    pub context: Vec<String>,
    /// Case provenance: `{"tags": [...], "sourceTraceId": <id or null>}`.
    pub metadata: Value,
    /// The merged suite and case variables.
    pub vars: BTreeMap<String, Value>,
}

/// A scorer's answer. `value` is always within `0.0..=1.0`; `is_passed` is the scorer's own
/// verdict when it gave one.
#[derive(Debug, Clone, PartialEq)]
pub struct CodeVerdict {
    pub value: f64,
    pub is_passed: Option<bool>,
    pub reason: Option<String>,
}

/// An adapter that scores one trial with user code. `Err(text)` is the failed score's reason:
/// what the caller shows in the report, so it names the failure and carries no secret.
#[async_trait::async_trait]
pub trait CodeScorer: Send + Sync {
    fn supports(&self, kind: &AssertionKind) -> bool;
    async fn score(&self, req: &CodeRequest) -> Result<CodeVerdict, String>;
}

/// The one JSON body an `http` scorer is POSTed and a `script` scorer is fed on stdin.
#[must_use]
pub fn scorer_payload(req: &CodeRequest) -> Value {
    serde_json::json!({
        "caseKey": req.case_key,
        "input": req.input,
        "output": serde_json::to_value(&req.output).unwrap_or(Value::Null),
        "expected": req.expected,
        "context": req.context,
        "metadata": req.metadata,
        "vars": req.vars,
    })
}

/// Reads a scorer answer: `{score, isPassed?, reason?}`. An answer over 64 KiB, non-JSON, the
/// wrong shape, or a score outside `0..=1` (or not finite) is an `Err` naming which.
pub fn parse_scorer_answer(body: &[u8]) -> Result<CodeVerdict, String> {
    if body.len() > MAX_SCORER_ANSWER_BYTES {
        return Err("The scorer answer is over 64 KiB.".to_owned());
    }
    let value: Value =
        serde_json::from_slice(body).map_err(|_| "The scorer answer is not JSON.".to_owned())?;
    let Some(object) = value.as_object() else {
        return Err("The scorer answer must be an object with a score.".to_owned());
    };
    let score = object
        .get("score")
        .and_then(Value::as_f64)
        .filter(|score| score.is_finite() && (0.0..=1.0).contains(score))
        .ok_or_else(|| "The scorer answer must contain a score between 0 and 1.".to_owned())?;
    let is_passed = match object.get("isPassed") {
        None | Some(Value::Null) => None,
        Some(Value::Bool(passed)) => Some(*passed),
        Some(_) => return Err("The scorer answer's isPassed must be a boolean.".to_owned()),
    };
    let reason = match object.get("reason") {
        None | Some(Value::Null) => None,
        Some(Value::String(text)) => Some(text.clone()),
        Some(_) => return Err("The scorer answer's reason must be a string.".to_owned()),
    };
    Ok(CodeVerdict {
        value: score,
        is_passed,
        reason,
    })
}

fn scorer_url_reason(policy: &EgressPolicy, url: &str) -> Result<(), String> {
    let parsed = reqwest::Url::parse(url).map_err(|_| "The scorer URL is not valid.".to_owned())?;
    if parsed.scheme() != "http" && parsed.scheme() != "https" {
        return Err("The scorer URL must be http or https.".to_owned());
    }
    // IP literals and private host names are checked here; DNS rebinding is the client's
    // resolver's job, so a re-check at call time does not need a second lookup.
    policy
        .check_url(url)
        .map_err(|_| "The scorer URL was refused by the network policy.".to_owned())
}

/// The `http` code scorer: POSTs the trial JSON to the assertion's URL with the client's egress
/// and retry conventions. Secrets for the assertion list are resolved once at build, so a missing
/// one fails the run before any trial runs.
pub struct HttpCodeScorer {
    client: reqwest::Client,
    policy: EgressPolicy,
    secrets: BTreeMap<String, String>,
}

impl HttpCodeScorer {
    /// Builds the scorer for `assertions`: every `{{ secrets.NAME }}` referenced by an `http`
    /// assertion's headers is resolved up front.
    ///
    /// # Errors
    /// `ProviderError::MissingSecret` when a referenced secret is not set.
    pub fn new(
        client: reqwest::Client,
        policy: EgressPolicy,
        secrets: &dyn SecretResolver,
        assertions: &[Assertion],
    ) -> Result<Self, ProviderError> {
        let mut names = BTreeSet::new();
        for assertion in assertions {
            if let AssertionKind::Http { headers, .. } = &assertion.kind {
                for value in headers.values() {
                    scan_secret_names(value, &mut names);
                }
            }
        }
        let resolved = resolve_secrets(&names, secrets)?;
        // The 64 KiB answer cap rides on the shared policy's body cap, whatever the caller set.
        let policy = EgressPolicy {
            max_body_bytes: MAX_SCORER_ANSWER_BYTES,
            ..policy
        };
        Ok(Self {
            client,
            policy,
            secrets: resolved,
        })
    }
}

#[async_trait::async_trait]
impl CodeScorer for HttpCodeScorer {
    fn supports(&self, kind: &AssertionKind) -> bool {
        matches!(kind, AssertionKind::Http { .. })
    }

    async fn score(&self, req: &CodeRequest) -> Result<CodeVerdict, String> {
        let AssertionKind::Http {
            url,
            headers,
            timeout_ms: _,
        } = &req.assertion.kind
        else {
            return Err("The scorer does not handle this assertion kind.".to_owned());
        };
        scorer_url_reason(&self.policy, url)?;
        let secrets = serde_json::to_value(&self.secrets).unwrap_or(Value::Null);
        let ctx = serde_json::json!({"secrets": secrets});
        let mut rendered: BTreeMap<String, String> = BTreeMap::new();
        for (name, template) in headers {
            let value = render_str(template, &ctx)
                .map_err(|_| "A scorer header could not be rendered.".to_owned())?;
            rendered.insert(name.clone(), value);
        }
        if !rendered
            .keys()
            .any(|key| key.eq_ignore_ascii_case("user-agent"))
        {
            rendered.insert("user-agent".to_owned(), "hyperion/0.1.0".to_owned());
        }
        let body = scorer_payload(req);
        let sent = Runner::new(&self.client, &self.policy)
            .execute_with_retries(
                "POST",
                url,
                &rendered,
                Some(&body),
                req.assertion.effective_timeout_ms(),
                false,
            )
            .await
            .map_err(|error| describe_http_error(&error))?;
        parse_scorer_answer(&sent.body)
    }
}

fn describe_http_error(error: &ProviderError) -> String {
    match error {
        ProviderError::Config(_) => "The scorer URL is not allowed.".to_owned(),
        ProviderError::Upstream { status } => format!("The scorer returned HTTP {status}."),
        ProviderError::Timeout => "The scorer did not answer before the timeout.".to_owned(),
        ProviderError::Network(_) => "The scorer could not be reached.".to_owned(),
        // Only an oversize body produces this in the shared HTTP runner.
        ProviderError::Response(_) => "The scorer answer is over 64 KiB.".to_owned(),
        ProviderError::Template(_) => "A scorer header could not be rendered.".to_owned(),
        ProviderError::MissingSecret(name) => format!("The secret {name} is not set."),
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        clippy::panic,
        reason = "tests"
    )]
    use super::*;
    use crate::http_client::{EgressPolicy, build_client};
    use crate::template::MapSecrets;
    use hyperion_core::TargetOutput;
    use wiremock::matchers::{body_partial_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn request_for(url: &str) -> CodeRequest {
        CodeRequest {
            assertion: Assertion {
                kind: AssertionKind::Http {
                    url: url.to_owned(),
                    headers: BTreeMap::new(),
                    timeout_ms: None,
                },
                metric: None,
                threshold: None,
                negate: false,
                weight: None,
            },
            case_key: "greet".to_owned(),
            input: serde_json::json!("hi"),
            output: TargetOutput {
                text: "hello".to_owned(),
                ..TargetOutput::default()
            },
            expected: Some("hello".to_owned()),
            context: Vec::new(),
            metadata: serde_json::json!({"tags": []}),
            vars: BTreeMap::new(),
        }
    }

    async fn score_with(server: &MockServer) -> Result<CodeVerdict, String> {
        let scorer = HttpCodeScorer::new(
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            &MapSecrets::default(),
            &[],
        )
        .unwrap();
        scorer
            .score(&request_for(&format!("{}/score", server.uri())))
            .await
    }

    #[tokio::test]
    async fn valid_answer_scores() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/score"))
            .and(body_partial_json(serde_json::json!({
                "caseKey": "greet",
                "input": "hi",
                "expected": "hello",
                "context": [],
                "metadata": {"tags": []},
                "vars": {},
                "output": {"text": "hello"},
            })))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"score": 0.9})),
            )
            .mount(&server)
            .await;
        let verdict = score_with(&server).await.unwrap();
        assert!((verdict.value - 0.9).abs() < 1e-9);
        assert_eq!(verdict.is_passed, None);
    }

    #[tokio::test]
    async fn explicit_is_passed_is_kept() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/score"))
            .respond_with(ResponseTemplate::new(200).set_body_json(
                serde_json::json!({"score": 0.2, "isPassed": true, "reason": "close enough"}),
            ))
            .mount(&server)
            .await;
        let verdict = score_with(&server).await.unwrap();
        assert_eq!(verdict.is_passed, Some(true));
        assert_eq!(verdict.reason.as_deref(), Some("close enough"));
    }

    #[tokio::test]
    async fn non_2xx_is_a_reason_not_a_panic() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/score"))
            .respond_with(ResponseTemplate::new(500).set_body_string("boom"))
            .mount(&server)
            .await;
        let error = score_with(&server).await.unwrap_err();
        assert!(error.contains("500"), "names the status: {error}");
    }

    #[tokio::test]
    async fn non_json_answer_is_a_reason() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/score"))
            .respond_with(ResponseTemplate::new(200).set_body_string("not json"))
            .mount(&server)
            .await;
        let error = score_with(&server).await.unwrap_err();
        assert!(error.contains("not JSON"), "{error}");
    }

    #[tokio::test]
    async fn out_of_range_score_is_a_reason() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/score"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"score": 1.5})),
            )
            .mount(&server)
            .await;
        let error = score_with(&server).await.unwrap_err();
        assert!(error.contains("between 0 and 1"), "{error}");
    }

    #[tokio::test]
    async fn headers_use_referenced_secrets() {
        use wiremock::matchers::header;
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/score"))
            .and(header("authorization", "Bearer tok-123"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"score": 1.0})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let assertion = Assertion {
            kind: AssertionKind::Http {
                url: format!("{}/score", server.uri()),
                headers: BTreeMap::from([(
                    "Authorization".to_owned(),
                    "Bearer {{ secrets.TOKEN }}".to_owned(),
                )]),
                timeout_ms: None,
            },
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        };
        let secrets = MapSecrets(BTreeMap::from([("TOKEN".to_owned(), "tok-123".to_owned())]));
        let scorer = HttpCodeScorer::new(
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            &secrets,
            std::slice::from_ref(&assertion),
        )
        .unwrap();
        let request = CodeRequest {
            assertion: assertion.clone(),
            case_key: "greet".to_owned(),
            input: serde_json::json!("hi"),
            output: TargetOutput {
                text: "hello".to_owned(),
                ..TargetOutput::default()
            },
            expected: None,
            context: Vec::new(),
            metadata: serde_json::json!({"tags": []}),
            vars: BTreeMap::new(),
        };
        let verdict = scorer.score(&request).await.unwrap();
        assert_eq!(verdict.value, 1.0);
        server.verify().await;
    }

    #[test]
    fn a_timeout_maps_to_a_reason_naming_it() {
        // The shared HTTP runner already proves it fires its deadline; this pins the mapping.
        assert!(describe_http_error(&ProviderError::Timeout).contains("before the timeout"));
        assert!(describe_http_error(&ProviderError::Upstream { status: 503 }).contains("503"));
    }

    #[tokio::test]
    async fn an_oversize_answer_is_a_reason() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/score"))
            .respond_with(
                ResponseTemplate::new(200).set_body_string("x".repeat(MAX_SCORER_ANSWER_BYTES + 1)),
            )
            .mount(&server)
            .await;
        let error = score_with(&server).await.unwrap_err();
        assert!(error.contains("64 KiB"), "{error}");
    }

    #[test]
    fn non_finite_and_wrong_shapes_are_reasons() {
        assert!(parse_scorer_answer(br#"{"score": 1e400}"#).is_err());
        assert!(parse_scorer_answer(br#"{"value": 0.5}"#).is_err());
        assert!(parse_scorer_answer(br#"[0.5]"#).is_err());
        assert!(parse_scorer_answer(br#"{"score": 0.5, "isPassed": "yes"}"#).is_err());
        let ok =
            parse_scorer_answer(br#"{"score": 0, "isPassed": false, "reason": null}"#).unwrap();
        assert_eq!(ok.value, 0.0);
        assert_eq!(ok.is_passed, Some(false));
    }

    #[test]
    fn oversize_answer_is_a_reason() {
        let big = vec![b'x'; MAX_SCORER_ANSWER_BYTES + 1];
        let error = parse_scorer_answer(&big).unwrap_err();
        assert!(error.contains("64 KiB"), "{error}");
    }

    #[test]
    fn bad_urls_are_reasons_before_any_send() {
        let policy = EgressPolicy::default();
        assert!(scorer_url_reason(&policy, "ftp://scorer.example.com").is_err());
        assert!(scorer_url_reason(&policy, "not a url").is_err());
        assert!(scorer_url_reason(&policy, "https://scorer.example.com/score").is_ok());
    }
}

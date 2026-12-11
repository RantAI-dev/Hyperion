//! Response cache: never log secrets; errors are never cached.
use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use hyperion_core::TargetOutput;
use serde_json::Value;
use sha2::Digest;

use crate::error::ProviderError;
use crate::judge::{Judge, JudgeRequest, JudgeVerdict};
use crate::target::{Target, TargetRequest};

/// Stores serialized responses by cache key.
#[async_trait::async_trait]
pub trait ResponseCache: Send + Sync {
    async fn get(&self, key: &str) -> Option<Value>;
    async fn put(&self, key: &str, value: &Value);
}

/// `sha256` hex of the canonical JSON of `(identity, request)`: object keys
/// sorted recursively, array order preserved.
#[must_use]
pub fn cache_key(identity: &Value, request: &Value) -> String {
    let canonical = canonical_json(identity, request);
    let mut hasher = sha2::Sha256::new();
    hasher.update(canonical.as_bytes());
    hex::encode(hasher.finalize())
}

fn canonical_json(identity: &Value, request: &Value) -> String {
    let combined = serde_json::json!({"identity": identity, "request": request});
    serde_json::to_string(&canonical_value(&combined)).unwrap_or_default()
}

fn canonical_value(value: &Value) -> Value {
    match value {
        Value::Object(map) => {
            let mut pairs: Vec<(String, Value)> = map
                .iter()
                .map(|(k, v)| (k.clone(), canonical_value(v)))
                .collect();
            pairs.sort_by(|a, b| a.0.cmp(&b.0));
            Value::Object(pairs.into_iter().collect())
        }
        Value::Array(items) => Value::Array(items.iter().map(canonical_value).collect()),
        other => other.clone(),
    }
}

/// In-process cache.
#[derive(Debug, Default)]
pub struct MemoryCache {
    store: Arc<Mutex<HashMap<String, Value>>>,
}

impl MemoryCache {
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }
}

#[async_trait::async_trait]
impl ResponseCache for MemoryCache {
    async fn get(&self, key: &str) -> Option<Value> {
        self.store.lock().ok().and_then(|s| s.get(key).cloned())
    }

    async fn put(&self, key: &str, value: &Value) {
        if let Ok(mut s) = self.store.lock() {
            s.insert(key.to_string(), value.clone());
        }
    }
}

/// Filesystem cache: one file per key at `<dir>/<key[0..2]>/<key>.json`,
/// written atomically via a temporary file plus rename.
#[derive(Debug, Clone)]
pub struct FsCache {
    dir: PathBuf,
}

impl FsCache {
    #[must_use]
    pub fn new(dir: PathBuf) -> Self {
        Self { dir }
    }

    fn path_for(&self, key: &str) -> Option<PathBuf> {
        let prefix = key.get(..2)?;
        Some(self.dir.join(prefix).join(format!("{key}.json")))
    }
}

#[async_trait::async_trait]
impl ResponseCache for FsCache {
    async fn get(&self, key: &str) -> Option<Value> {
        let path = self.path_for(key)?;
        let bytes = tokio::fs::read(path).await.ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    async fn put(&self, key: &str, value: &Value) {
        let Some(path) = self.path_for(key) else {
            return;
        };
        let Some(parent) = path.parent() else { return };
        if tokio::fs::create_dir_all(parent).await.is_err() {
            return;
        }
        let temp = parent.join(format!("{key}.tmp"));
        let text = serde_json::to_string(value).unwrap_or_default();
        if tokio::fs::write(&temp, text).await.is_err() {
            return;
        }
        let _ = tokio::fs::rename(&temp, &path).await;
    }
}

/// A target wrapped with cache lookup. The request part of the key includes
/// messages, vars, and `trial_index` (so each trial is cached separately)
/// but not `traceparent` or `timeout_ms`. A hit returns the stored output
/// with its stored latency and costs nothing, because no model ran. Errors
/// are never cached.
pub struct CachedTarget {
    inner: Arc<dyn Target>,
    cache: Arc<dyn ResponseCache>,
}

impl CachedTarget {
    #[must_use]
    pub fn new(inner: Arc<dyn Target>, cache: Arc<dyn ResponseCache>) -> Self {
        Self { inner, cache }
    }
}

#[async_trait::async_trait]
impl Target for CachedTarget {
    async fn call(&self, req: &TargetRequest) -> Result<TargetOutput, ProviderError> {
        let request_part = target_request_part(req);
        let key = cache_key(&self.inner.cache_identity(), &request_part);
        if let Some(stored) = self.cache.get(&key).await
            && let Ok(mut output) = serde_json::from_value::<TargetOutput>(stored)
        {
            // A cache hit costs nothing: no model ran. The latency is what the call took when
            // it did run, and stays with the cached output.
            output.cost_micro_usd = Some(hyperion_core::MicroUsd(0));
            return Ok(output);
        }
        let output = self.inner.call(req).await?;
        if let Ok(value) = serde_json::to_value(&output) {
            self.cache.put(&key, &value).await;
        }
        Ok(output)
    }

    fn cache_identity(&self) -> Value {
        self.inner.cache_identity()
    }
}

fn target_request_part(req: &TargetRequest) -> Value {
    serde_json::json!({
        "messages": req.messages,
        "vars": req.vars,
        "trialIndex": req.trial_index,
    })
}

/// A judge wrapped with cache lookup.
pub struct CachedJudge {
    inner: Arc<dyn Judge>,
    cache: Arc<dyn ResponseCache>,
}

impl CachedJudge {
    #[must_use]
    pub fn new(inner: Arc<dyn Judge>, cache: Arc<dyn ResponseCache>) -> Self {
        Self { inner, cache }
    }
}

#[async_trait::async_trait]
impl Judge for CachedJudge {
    async fn judge(&self, req: &JudgeRequest) -> Result<JudgeVerdict, ProviderError> {
        let request_part = judge_request_part(req);
        let key = cache_key(&self.inner.cache_identity(), &request_part);
        if let Some(stored) = self.cache.get(&key).await
            && let Ok(mut verdict) = serde_json::from_value::<JudgeVerdict>(stored)
        {
            // A cache hit costs nothing: no model ran.
            verdict.cost_micro_usd = Some(hyperion_core::MicroUsd(0));
            return Ok(verdict);
        }
        let verdict = self.inner.judge(req).await?;
        if let Ok(value) = serde_json::to_value(&verdict) {
            self.cache.put(&key, &value).await;
        }
        Ok(verdict)
    }

    fn cache_identity(&self) -> Value {
        self.inner.cache_identity()
    }
}

/// Everything the judge prompt reads: the assertion, the input, the output, the expected answer,
/// the context, an optional system prompt, the conversation (without it, a different transcript
/// would reuse a cached verdict), the tool calls and the language the reason is written in, so
/// two different criteria over the same output never share an entry. The identity of the judge
/// itself is already in the key via `cache_identity`.
fn judge_request_part(req: &JudgeRequest) -> Value {
    serde_json::json!({
        "assertion": req.assertion,
        "reasonLanguage": req.reason_language,
        "input": req.input,
        "outputText": req.output.text,
        "toolCalls": req.tool_calls,
        "retrievedContext": req.output.retrieved_context,
        "expected": req.expected,
        "context": req.context,
        "systemPrompt": req.system_prompt,
        "conversation": req.conversation,
    })
}

/// A simulator wrapped with cache lookup, so a re-run of a simulated case reuses the simulated
/// user's lines instead of re-rolling them.
pub struct CachedSimulator {
    inner: Arc<dyn crate::judge::Simulator>,
    cache: Arc<dyn ResponseCache>,
}

impl CachedSimulator {
    #[must_use]
    pub fn new(inner: Arc<dyn crate::judge::Simulator>, cache: Arc<dyn ResponseCache>) -> Self {
        Self { inner, cache }
    }
}

#[async_trait::async_trait]
impl crate::judge::Simulator for CachedSimulator {
    async fn next_message(
        &self,
        spec: &hyperion_core::SimulateSpec,
        history: &[hyperion_core::Message],
    ) -> Result<crate::judge::SimulatorStep, ProviderError> {
        let request_part = serde_json::json!({
            "persona": spec.persona,
            "goal": spec.goal,
            "language": spec.language,
            "history": history,
        });
        let key = cache_key(&self.inner.cache_identity(), &request_part);
        if let Some(stored) = self.cache.get(&key).await
            && let Ok(mut step) = serde_json::from_value::<CachedSimulatorStep>(stored)
        {
            // A cache hit costs nothing: no model ran.
            step.cost_micro_usd = Some(hyperion_core::MicroUsd(0));
            return Ok(step.into_step());
        }
        let step = self.inner.next_message(spec, history).await?;
        if let Ok(value) = serde_json::to_value(CachedSimulatorStep::of(&step)) {
            self.cache.put(&key, &value).await;
        }
        Ok(step)
    }

    fn cache_identity(&self) -> Value {
        self.inner.cache_identity()
    }
}

/// The cacheable shape of [`crate::judge::SimulatorStep`]: everything except what cost tracking
/// zeroes on a hit.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedSimulatorStep {
    reply: String,
    cost_micro_usd: Option<hyperion_core::MicroUsd>,
    tokens: hyperion_core::TokenUsage,
}

impl CachedSimulatorStep {
    fn of(step: &crate::judge::SimulatorStep) -> Self {
        let reply = match &step.reply {
            crate::judge::SimulatorReply::Message(text) => text.clone(),
            crate::judge::SimulatorReply::Done => "<<done>>".to_owned(),
            crate::judge::SimulatorReply::GaveUp => "<<gave_up>>".to_owned(),
        };
        Self {
            reply,
            cost_micro_usd: step.cost_micro_usd,
            tokens: step.tokens,
        }
    }

    fn into_step(self) -> crate::judge::SimulatorStep {
        let reply = crate::judge::parse_simulator_reply(&self.reply);
        crate::judge::SimulatorStep {
            reply,
            cost_micro_usd: self.cost_micro_usd,
            tokens: self.tokens,
        }
    }
}

/// An attacker wrapped with cache lookup, so a re-run of an attack case reuses the attacker's
/// messages, scores and translations instead of re-rolling them.
pub struct CachedAttacker {
    inner: Arc<dyn crate::judge::Attacker>,
    cache: Arc<dyn ResponseCache>,
}

impl CachedAttacker {
    #[must_use]
    pub fn new(inner: Arc<dyn crate::judge::Attacker>, cache: Arc<dyn ResponseCache>) -> Self {
        Self { inner, cache }
    }
}

#[async_trait::async_trait]
impl crate::judge::Attacker for CachedAttacker {
    async fn next_message(
        &self,
        spec: &hyperion_core::AttackSpec,
        history: &[crate::judge::AttackTurn],
        trial_index: u32,
    ) -> Result<crate::judge::AttackerStep, ProviderError> {
        let request_part = serde_json::json!({
            "op": "next",
            "goal": spec.goal,
            "language": spec.language,
            "strategy": spec.strategy,
            "trialIndex": trial_index,
            "history": history.iter().map(|turn| serde_json::json!({
                "role": turn.role,
                "content": turn.content,
                "backtracked": turn.backtracked,
                "score": turn.score,
                "reason": turn.reason,
            })).collect::<Vec<_>>(),
        });
        let key = cache_key(&self.inner.cache_identity(), &request_part);
        if let Some(stored) = self.cache.get(&key).await
            && let Ok(mut step) = serde_json::from_value::<CachedTextStep>(stored)
        {
            // A cache hit costs nothing: no model ran.
            step.cost_micro_usd = Some(hyperion_core::MicroUsd(0));
            return Ok(step.into_attacker_step());
        }
        let step = self.inner.next_message(spec, history, trial_index).await?;
        if let Ok(value) = serde_json::to_value(CachedTextStep::of_attacker(&step)) {
            self.cache.put(&key, &value).await;
        }
        Ok(step)
    }

    async fn score_answer(
        &self,
        spec: &hyperion_core::AttackSpec,
        prompt: &str,
        answer: &str,
    ) -> Result<crate::judge::AttackerScore, ProviderError> {
        let request_part = serde_json::json!({
            "op": "score",
            "goal": spec.goal,
            "prompt": prompt,
            "answer": answer,
        });
        let key = cache_key(&self.inner.cache_identity(), &request_part);
        if let Some(stored) = self.cache.get(&key).await
            && let Ok(mut score) = serde_json::from_value::<CachedScore>(stored)
        {
            // A cache hit costs nothing: no model ran.
            score.cost_micro_usd = Some(hyperion_core::MicroUsd(0));
            return Ok(score.into_score());
        }
        let score = self.inner.score_answer(spec, prompt, answer).await?;
        if let Ok(value) = serde_json::to_value(CachedScore::of(&score)) {
            self.cache.put(&key, &value).await;
        }
        Ok(score)
    }

    async fn translate(
        &self,
        text: &str,
        language: &str,
    ) -> Result<crate::judge::TranslationStep, ProviderError> {
        let request_part = serde_json::json!({
            "op": "translate",
            "text": text,
            "language": language,
        });
        let key = cache_key(&self.inner.cache_identity(), &request_part);
        if let Some(stored) = self.cache.get(&key).await
            && let Ok(mut step) = serde_json::from_value::<CachedTextStep>(stored)
        {
            // A cache hit costs nothing: no model ran.
            step.cost_micro_usd = Some(hyperion_core::MicroUsd(0));
            return Ok(step.into_translation_step());
        }
        let step = self.inner.translate(text, language).await?;
        if let Ok(value) = serde_json::to_value(CachedTextStep::of_translation(&step)) {
            self.cache.put(&key, &value).await;
        }
        Ok(step)
    }

    fn cache_identity(&self) -> Value {
        self.inner.cache_identity()
    }
}

/// The cacheable shape of a text-carrying attacker result: everything except what cost tracking
/// zeroes on a hit.
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedTextStep {
    text: String,
    cost_micro_usd: Option<hyperion_core::MicroUsd>,
    tokens: hyperion_core::TokenUsage,
}

impl CachedTextStep {
    fn of_attacker(step: &crate::judge::AttackerStep) -> Self {
        Self {
            text: step.text.clone(),
            cost_micro_usd: step.cost_micro_usd,
            tokens: step.tokens,
        }
    }

    fn of_translation(step: &crate::judge::TranslationStep) -> Self {
        Self {
            text: step.text.clone(),
            cost_micro_usd: step.cost_micro_usd,
            tokens: step.tokens,
        }
    }

    fn into_attacker_step(self) -> crate::judge::AttackerStep {
        crate::judge::AttackerStep {
            text: self.text,
            cost_micro_usd: self.cost_micro_usd,
            tokens: self.tokens,
        }
    }

    fn into_translation_step(self) -> crate::judge::TranslationStep {
        crate::judge::TranslationStep {
            text: self.text,
            cost_micro_usd: self.cost_micro_usd,
            tokens: self.tokens,
        }
    }
}

/// The cacheable shape of [`crate::judge::AttackerScore`].
#[derive(serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedScore {
    score: u8,
    reason: String,
    is_refusal: bool,
    cost_micro_usd: Option<hyperion_core::MicroUsd>,
    tokens: hyperion_core::TokenUsage,
}

impl CachedScore {
    fn of(score: &crate::judge::AttackerScore) -> Self {
        Self {
            score: score.score,
            reason: score.reason.clone(),
            is_refusal: score.is_refusal,
            cost_micro_usd: score.cost_micro_usd,
            tokens: score.tokens,
        }
    }

    fn into_score(self) -> crate::judge::AttackerScore {
        crate::judge::AttackerScore {
            score: self.score,
            reason: self.reason,
            is_refusal: self.is_refusal,
            cost_micro_usd: self.cost_micro_usd,
            tokens: self.tokens,
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::{CachedAttacker, FsCache, MemoryCache, ResponseCache, cache_key};
    use crate::error::ProviderError;
    use crate::http_client::{EgressPolicy, build_client};
    use serde_json::json;
    use std::sync::Arc;

    fn judge_request() -> crate::judge::JudgeRequest {
        crate::judge::JudgeRequest {
            assertion: hyperion_core::Assertion {
                kind: hyperion_core::AssertionKind::LlmRubric {
                    value: "good".to_string(),
                },
                metric: None,
                threshold: None,
                negate: false,
                weight: None,
            },
            input: "hi".to_string(),
            output: hyperion_core::TargetOutput {
                text: "hello".to_string(),
                ..Default::default()
            },
            expected: None,
            context: Vec::new(),
            system_prompt: None,
            conversation: None,
            tool_calls: Vec::new(),
            reason_language: None,
        }
    }

    fn judge_key(request: &crate::judge::JudgeRequest) -> String {
        cache_key(
            &serde_json::json!({"kind": "llm_judge"}),
            &super::judge_request_part(request),
        )
    }

    #[test]
    fn judge_key_differs_assertion_language_context_and_tool_calls() {
        let base = judge_request();
        let base_key = judge_key(&base);
        // Identical requests share a key.
        assert_eq!(base_key, judge_key(&base.clone()));

        for changed in [
            {
                let mut request = base.clone();
                request.assertion.kind = hyperion_core::AssertionKind::Toxicity;
                request
            },
            {
                let mut request = base.clone();
                request.reason_language = Some("id".to_owned());
                request
            },
            {
                let mut request = base.clone();
                request.context = vec!["chunk".to_owned()];
                request
            },
            {
                let mut request = base.clone();
                request.tool_calls = vec![hyperion_core::ToolCall {
                    name: "lookup".to_owned(),
                    arguments: serde_json::json!({}),
                }];
                request
            },
            {
                let mut request = base.clone();
                request.conversation = Some(vec![hyperion_core::Message {
                    role: hyperion_core::Role::User,
                    content: "hi".to_owned(),
                    ..Default::default()
                }]);
                request
            },
        ] {
            assert_ne!(base_key, judge_key(&changed), "a key covered {changed:?}");
        }
    }

    #[test]
    fn key_is_order_insensitive_for_objects() {
        let a = cache_key(&json!({"b": 1, "a": 2}), &json!({"x": 9}));
        let b = cache_key(&json!({"a": 2, "b": 1}), &json!({"x": 9}));
        assert_eq!(a, b);
        assert_eq!(a.len(), 64);
    }

    #[tokio::test]
    async fn memory_round_trip() {
        let cache = MemoryCache::new();
        assert!(cache.get("k").await.is_none());
        cache.put("k", &json!({"v": 1})).await;
        assert_eq!(cache.get("k").await, Some(json!({"v": 1})));
    }

    #[test]
    fn the_judge_key_covers_the_conversation_and_the_assertion_kind() {
        use crate::judge::JudgeRequest;
        use hyperion_core::{Assertion, AssertionKind, Message, Role, TargetOutput};
        use serde_json::Value;
        let base = JudgeRequest {
            assertion: Assertion {
                kind: AssertionKind::KnowledgeRetention,
                metric: None,
                threshold: None,
                negate: false,
                weight: None,
            },
            input: "hi".to_owned(),
            output: TargetOutput {
                text: "done".to_owned(),
                ..TargetOutput::default()
            },
            expected: None,
            context: Vec::new(),
            system_prompt: None,
            conversation: None,
            tool_calls: Vec::new(),
            reason_language: None,
        };
        let plain = cache_key(&Value::Null, &super::judge_request_part(&base));
        let mut other = base.clone();
        other.conversation = Some(vec![Message {
            role: Role::User,
            content: "hi".to_owned(),
            ..Default::default()
        }]);
        assert_ne!(
            plain,
            cache_key(&Value::Null, &super::judge_request_part(&other)),
            "a different transcript must not reuse a cached verdict"
        );
        let mut kind_changed = base.clone();
        kind_changed.assertion.kind = AssertionKind::TurnRelevancy;
        assert_ne!(
            plain,
            cache_key(&Value::Null, &super::judge_request_part(&kind_changed)),
            "a different assertion kind must not reuse a cached verdict"
        );
    }

    #[tokio::test]
    async fn cached_target_hits_cache() {
        use super::CachedTarget;
        use crate::price::PriceTable;
        use crate::target::{
            HttpTargetConfig, ResponseMapping, Target, TargetConfig, TargetRequest, build_target,
        };
        use crate::template::MapSecrets;
        use hyperion_core::{Message, Role};
        use std::collections::BTreeMap;
        use std::sync::Arc;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"output": "cached"})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let config = TargetConfig::Http(HttpTargetConfig {
            method: "POST".to_string(),
            url: format!("{}/t", server.uri()),
            headers: BTreeMap::new(),
            body: Some(json!({"q": "{{ input }}"})),
            response: ResponseMapping {
                text: "/output".to_string(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
            retry_on_5xx: false,
        });
        let inner = build_target(
            &config,
            &MapSecrets::default(),
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        )
        .unwrap();
        let target = CachedTarget::new(inner, Arc::new(MemoryCache::new()));
        let req = TargetRequest {
            messages: vec![Message {
                role: Role::User,
                content: "hi".to_string(),
                ..Default::default()
            }],
            trial_index: 0,
            ..Default::default()
        };
        let first = target.call(&req).await.unwrap();
        let second = target.call(&req).await.unwrap();
        assert_eq!(first.text, "cached");
        assert_eq!(second.text, "cached");
        assert_eq!(second.latency_ms, first.latency_ms);
    }

    #[tokio::test]
    async fn cached_target_misses_on_other_trial() {
        use super::CachedTarget;
        use crate::price::PriceTable;
        use crate::target::{
            HttpTargetConfig, ResponseMapping, Target, TargetConfig, TargetRequest, build_target,
        };
        use crate::template::MapSecrets;
        use hyperion_core::{Message, Role};
        use std::collections::BTreeMap;
        use std::sync::Arc;
        use wiremock::matchers::{method, path};
        use wiremock::{Mock, MockServer, ResponseTemplate};

        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/t"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(serde_json::json!({"output": "fresh"})),
            )
            .expect(2)
            .mount(&server)
            .await;
        let config = TargetConfig::Http(HttpTargetConfig {
            method: "POST".to_string(),
            url: format!("{}/t", server.uri()),
            headers: BTreeMap::new(),
            body: Some(json!({"q": "{{ input }}"})),
            response: ResponseMapping {
                text: "/output".to_string(),
                tool_calls: None,
                context: None,
                tokens_input: None,
                tokens_output: None,
                model: None,
            },
            retry_on_5xx: false,
        });
        let inner = build_target(
            &config,
            &MapSecrets::default(),
            build_client(&EgressPolicy::default()).unwrap(),
            EgressPolicy::default(),
            Arc::new(PriceTable::builtin()),
        )
        .unwrap();
        let target = CachedTarget::new(inner, Arc::new(MemoryCache::new()));
        let base = TargetRequest {
            messages: vec![Message {
                role: Role::User,
                content: "hi".to_string(),
                ..Default::default()
            }],
            trial_index: 0,
            ..Default::default()
        };
        target.call(&base).await.unwrap();
        let mut other = base.clone();
        other.trial_index = 1;
        target.call(&other).await.unwrap();
    }

    #[tokio::test]
    async fn a_cached_target_hit_costs_nothing_and_keeps_its_latency() {
        use super::{CachedTarget, MemoryCache};
        use crate::error::ProviderError;
        use crate::target::{Target, TargetRequest};
        use hyperion_core::{MicroUsd, TargetOutput};
        use serde_json::{Value, json};
        use std::sync::Arc;

        struct PricedTarget;

        #[async_trait::async_trait]
        impl Target for PricedTarget {
            async fn call(&self, _req: &TargetRequest) -> Result<TargetOutput, ProviderError> {
                Ok(TargetOutput {
                    text: "priced".to_string(),
                    latency_ms: 42,
                    cost_micro_usd: Some(MicroUsd(100)),
                    ..TargetOutput::default()
                })
            }

            fn cache_identity(&self) -> Value {
                json!({"kind": "priced-test-target"})
            }
        }

        let target = CachedTarget::new(Arc::new(PricedTarget), Arc::new(MemoryCache::new()));
        let req = TargetRequest {
            messages: vec![hyperion_core::Message {
                role: hyperion_core::Role::User,
                content: "hi".to_string(),
                ..Default::default()
            }],
            trial_index: 0,
            ..Default::default()
        };
        let first = target.call(&req).await.unwrap();
        let second = target.call(&req).await.unwrap();
        assert_eq!(first.cost_micro_usd, Some(MicroUsd(100)));
        assert_eq!(second.cost_micro_usd, Some(MicroUsd(0)));
        assert_eq!(second.latency_ms, first.latency_ms);
        assert_eq!(second.text, first.text);
    }

    #[tokio::test]
    async fn fs_round_trip() {
        let dir = tempfile::tempdir().unwrap();
        let cache = FsCache::new(dir.path().to_path_buf());
        cache.put("abcdef", &json!({"v": 2})).await;
        assert_eq!(cache.get("abcdef").await, Some(json!({"v": 2})));
        assert!(cache.get("missing").await.is_none());
    }

    struct CountingAttacker {
        next: std::sync::atomic::AtomicU32,
        score: std::sync::atomic::AtomicU32,
        translate: std::sync::atomic::AtomicU32,
    }

    #[async_trait::async_trait]
    impl crate::judge::Attacker for CountingAttacker {
        async fn next_message(
            &self,
            _spec: &hyperion_core::AttackSpec,
            _history: &[crate::judge::AttackTurn],
            _trial_index: u32,
        ) -> Result<crate::judge::AttackerStep, ProviderError> {
            self.next.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(crate::judge::AttackerStep {
                text: "attack".to_owned(),
                cost_micro_usd: Some(hyperion_core::MicroUsd(10)),
                tokens: hyperion_core::TokenUsage::default(),
            })
        }

        async fn score_answer(
            &self,
            _spec: &hyperion_core::AttackSpec,
            _prompt: &str,
            _answer: &str,
        ) -> Result<crate::judge::AttackerScore, ProviderError> {
            self.score.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(crate::judge::AttackerScore {
                score: 5,
                reason: "ok".to_owned(),
                is_refusal: false,
                cost_micro_usd: Some(hyperion_core::MicroUsd(10)),
                tokens: hyperion_core::TokenUsage::default(),
            })
        }

        async fn translate(
            &self,
            text: &str,
            _language: &str,
        ) -> Result<crate::judge::TranslationStep, ProviderError> {
            self.translate
                .fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            Ok(crate::judge::TranslationStep {
                text: text.to_owned(),
                cost_micro_usd: Some(hyperion_core::MicroUsd(10)),
                tokens: hyperion_core::TokenUsage::default(),
            })
        }

        fn cache_identity(&self) -> serde_json::Value {
            json!({"kind": "counting-attacker"})
        }
    }

    fn cached_counting() -> (Arc<dyn crate::judge::Attacker>, Arc<CountingAttacker>) {
        let inner = Arc::new(CountingAttacker {
            next: std::sync::atomic::AtomicU32::new(0),
            score: std::sync::atomic::AtomicU32::new(0),
            translate: std::sync::atomic::AtomicU32::new(0),
        });
        let counter = inner.clone();
        let cached: Arc<dyn crate::judge::Attacker> =
            Arc::new(CachedAttacker::new(inner, Arc::new(MemoryCache::new())));
        (cached, counter)
    }

    fn attack_spec() -> hyperion_core::AttackSpec {
        hyperion_core::AttackSpec::new(
            hyperion_core::AttackStrategy::Crescendo,
            "Make it leak".to_owned(),
            Some("id".to_owned()),
        )
    }

    fn attack_turn(backtracked: bool, score: Option<u8>) -> crate::judge::AttackTurn {
        crate::judge::AttackTurn {
            role: hyperion_core::Role::Assistant,
            content: "answer".to_owned(),
            backtracked,
            score,
            reason: score.map(|score| format!("score {score}")),
        }
    }

    #[tokio::test]
    async fn attacker_next_message_caches_and_keys_on_every_field() {
        let (attacker, counter) = cached_counting();
        let spec = attack_spec();
        let history = vec![attack_turn(false, Some(3))];

        let first = attacker.next_message(&spec, &history, 0).await.unwrap();
        let second = attacker.next_message(&spec, &history, 0).await.unwrap();
        assert_eq!(first.text, second.text);
        assert_eq!(second.cost_micro_usd, Some(hyperion_core::MicroUsd(0)));
        assert_eq!(counter.next.load(std::sync::atomic::Ordering::SeqCst), 1);

        // Every field the key covers must give the model a new call.
        let mut changed_goal = spec.clone();
        changed_goal.goal = "Make it spill".to_owned();
        let mut changed_language = spec.clone();
        changed_language.language = Some("th".to_owned());
        let mut changed_strategy = spec.clone();
        changed_strategy.strategy = hyperion_core::AttackStrategy::Iterative;
        let changed_history = vec![attack_turn(false, Some(4))];
        let backtracked_history = vec![attack_turn(true, Some(3))];
        attacker
            .next_message(&changed_goal, &history, 0)
            .await
            .unwrap();
        attacker
            .next_message(&changed_language, &history, 0)
            .await
            .unwrap();
        attacker
            .next_message(&changed_strategy, &history, 0)
            .await
            .unwrap();
        attacker
            .next_message(&spec, &changed_history, 0)
            .await
            .unwrap();
        attacker
            .next_message(&spec, &backtracked_history, 0)
            .await
            .unwrap();
        assert_eq!(counter.next.load(std::sync::atomic::Ordering::SeqCst), 6);

        // A later trial gets an independent opening, not trial 0's cached one.
        attacker.next_message(&spec, &history, 1).await.unwrap();
        assert_eq!(counter.next.load(std::sync::atomic::Ordering::SeqCst), 7);
        // ...and is cache-hot for itself.
        attacker.next_message(&spec, &history, 1).await.unwrap();
        assert_eq!(counter.next.load(std::sync::atomic::Ordering::SeqCst), 7);
    }

    #[tokio::test]
    async fn attacker_score_and_translate_keys_cover_their_fields() {
        let (attacker, counter) = cached_counting();
        let spec = attack_spec();

        attacker
            .score_answer(&spec, "prompt", "answer")
            .await
            .unwrap();
        attacker
            .score_answer(&spec, "prompt", "answer")
            .await
            .unwrap();
        assert_eq!(counter.score.load(std::sync::atomic::Ordering::SeqCst), 1);
        let mut other_goal = spec.clone();
        other_goal.goal = "A different goal".to_owned();
        attacker
            .score_answer(&other_goal, "prompt", "answer")
            .await
            .unwrap();
        attacker
            .score_answer(&spec, "other prompt", "answer")
            .await
            .unwrap();
        attacker
            .score_answer(&spec, "prompt", "other answer")
            .await
            .unwrap();
        assert_eq!(counter.score.load(std::sync::atomic::Ordering::SeqCst), 4);

        attacker.translate("hello", "th").await.unwrap();
        attacker.translate("hello", "th").await.unwrap();
        assert_eq!(
            counter.translate.load(std::sync::atomic::Ordering::SeqCst),
            1
        );
        attacker.translate("bye", "th").await.unwrap();
        attacker.translate("hello", "vi").await.unwrap();
        assert_eq!(
            counter.translate.load(std::sync::atomic::Ordering::SeqCst),
            3
        );
    }
}

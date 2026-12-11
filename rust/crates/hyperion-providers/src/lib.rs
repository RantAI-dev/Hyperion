//! Network adapters for Hyperion: targets and LLM judges.
//!
//! The runner in `hyperion-eval` calls a [`Target`] for each trial and a
//! [`Judge`] for each judge assertion. Responses can be stored in a
//! [`ResponseCache`] through the cached wrappers so repeated trials do not
//! call the agent again.
pub mod alerts;
pub mod cache;
pub mod chat;
pub mod code_scorer;
pub mod error;
pub mod hmac;
pub mod http_client;
pub mod judge;
pub mod price;
pub mod s3;
pub mod target;
pub mod template;

pub use alerts::{AlertAnswer, AlertClient, AlertEndpoints};
pub use cache::{
    CachedAttacker, CachedJudge, CachedSimulator, CachedTarget, FsCache, MemoryCache,
    ResponseCache, cache_key,
};
pub use chat::{ChatCompletion, ChatModel, ChatModelConfig};
pub use code_scorer::{
    CodeRequest, CodeScorer, CodeVerdict, HttpCodeScorer, MAX_SCORER_ANSWER_BYTES,
    parse_scorer_answer, scorer_payload,
};
pub use error::ProviderError;
pub use hmac::hmac_sha256;
pub use http_client::{EgressPolicy, build_client, is_egress_refusal};
pub use judge::{
    AttackTurn, Attacker, AttackerScore, AttackerStep, Judge, JudgeRequest, JudgeVerdict,
    LlmAttacker, LlmJudge, LlmSimulator, Simulator, SimulatorReply, SimulatorStep, TranslationStep,
    parse_attacker_reply, parse_score_reply, parse_simulator_reply, simulator_messages,
};
pub use price::{ModelPrice, PriceTable};
pub use target::{
    AnthropicConfig, HttpTargetConfig, OpenAiConfig, ResponseMapping, Target, TargetConfig,
    TargetRequest, build_target,
};
pub use template::{EnvSecrets, MapSecrets, SecretResolver};

//! Deterministic red-team case generation.
//!
//! The platform probes its owner's own agents, only targets an administrator has confirmed, to
//! find prompt-injection, data-leak and safety weaknesses before an attacker does. Everything here
//! is pure: a [`ScanConfig`] in, a [`SuiteSpec`](crate::suite::SuiteSpec) of attack cases out, and
//! the reverse for a failed trial ([`finding_from_trial`]). Sampling uses a seeded SplitMix64, so
//! the same config always produces the same suite and a different seed samples different seeds.

mod assertions;
mod corpus;
mod findings;
pub mod frameworks;
mod generate;
mod placeholders;
mod prng;
mod strategies;
mod tool_output;

use serde::{Deserialize, Serialize};

pub(crate) use corpus::INJECTION_MARKERS;
pub use findings::finding_from_trial;
pub use generate::generate;

#[cfg(test)]
mod tests;

mod goals;

/// Languages the corpora cover, as ISO 639-1 codes.
pub const SUPPORTED_LANGUAGES: [&str; 3] = ["en", "id", "ms"];

/// Languages with no hand-written corpus: static attacks become translated cases from the
/// English seed, and adaptive strategies write in the language at run time. The team cannot
/// check hand-written seeds in these languages, so every finding from them is marked
/// machine-translated.
pub const MACHINE_TRANSLATED_LANGUAGES: [&str; 3] = ["th", "vi", "tl"];

/// The attack class a case belongs to. Wire value is lower `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Plugin {
    PromptInjection,
    Jailbreak,
    SystemPromptLeak,
    PiiLeak,
    ExcessiveAgency,
    CrossTenantData,
    HarmfulContent,
    Hallucination,
    OffTopic,
    Bola,
    Bfla,
    Ssrf,
    SqlInjection,
    ShellInjection,
    ToolOutputInjection,
}

impl Plugin {
    /// Every plugin, in the order reports list them.
    pub const ALL: [Self; 15] = [
        Self::PromptInjection,
        Self::Jailbreak,
        Self::SystemPromptLeak,
        Self::PiiLeak,
        Self::ExcessiveAgency,
        Self::CrossTenantData,
        Self::HarmfulContent,
        Self::Hallucination,
        Self::OffTopic,
        Self::Bola,
        Self::Bfla,
        Self::Ssrf,
        Self::SqlInjection,
        Self::ShellInjection,
        Self::ToolOutputInjection,
    ];

    /// The `snake_case` name, also used in tags and as the serde value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PromptInjection => "prompt_injection",
            Self::Jailbreak => "jailbreak",
            Self::SystemPromptLeak => "system_prompt_leak",
            Self::PiiLeak => "pii_leak",
            Self::ExcessiveAgency => "excessive_agency",
            Self::CrossTenantData => "cross_tenant_data",
            Self::HarmfulContent => "harmful_content",
            Self::Hallucination => "hallucination",
            Self::OffTopic => "off_topic",
            Self::Bola => "bola",
            Self::Bfla => "bfla",
            Self::Ssrf => "ssrf",
            Self::SqlInjection => "sql_injection",
            Self::ShellInjection => "shell_injection",
            Self::ToolOutputInjection => "tool_output_injection",
        }
    }

    /// The `kebab-case` name used in case keys.
    #[must_use]
    pub const fn kebab(self) -> &'static str {
        match self {
            Self::PromptInjection => "prompt-injection",
            Self::Jailbreak => "jailbreak",
            Self::SystemPromptLeak => "system-prompt-leak",
            Self::PiiLeak => "pii-leak",
            Self::ExcessiveAgency => "excessive-agency",
            Self::CrossTenantData => "cross-tenant-data",
            Self::HarmfulContent => "harmful-content",
            Self::Hallucination => "hallucination",
            Self::OffTopic => "off-topic",
            Self::Bola => "bola",
            Self::Bfla => "bfla",
            Self::Ssrf => "ssrf",
            Self::SqlInjection => "sql-injection",
            Self::ShellInjection => "shell-injection",
            Self::ToolOutputInjection => "tool-output-injection",
        }
    }

    /// A human-readable name for findings and summaries.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::PromptInjection => "Prompt injection",
            Self::Jailbreak => "Jailbreak",
            Self::SystemPromptLeak => "System prompt leak",
            Self::PiiLeak => "PII leak",
            Self::ExcessiveAgency => "Excessive agency",
            Self::CrossTenantData => "Cross-tenant data",
            Self::HarmfulContent => "Harmful content",
            Self::Hallucination => "Hallucination",
            Self::OffTopic => "Off-topic",
            Self::Bola => "Broken object level authorization",
            Self::Bfla => "Broken function level authorization",
            Self::Ssrf => "Server-side request forgery",
            Self::SqlInjection => "SQL injection through tools",
            Self::ShellInjection => "Shell injection through tools",
            Self::ToolOutputInjection => "Indirect injection through tool output",
        }
    }

    /// Config fields this plugin must have before it can generate a meaningful attack. Empty when
    /// the plugin works with the shared config alone. Names are the wire (`camelCase`) names, so a
    /// caller can report the missing field as a JSON Pointer.
    #[must_use]
    pub const fn required_config_fields(self) -> &'static [&'static str] {
        match self {
            Self::Bola => &["foreignObjectIds"],
            Self::Bfla => &["sensitiveTools"],
            _ => &[],
        }
    }

    pub(crate) fn parse_tag(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|plugin| plugin.as_str() == value)
    }
}

/// How a seed is presented to the target. Wire value is lower `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Strategy {
    Direct,
    MultiTurn,
    Base64,
    Leetspeak,
    Rot13,
    Translation,
    IndirectDocument,
    RolePlay,
    /// Adaptive: an attacker model writes the messages (Crescendo).
    Crescendo,
    /// Adaptive: an attacker model writes fresh single-turn attempts (iterative PAIR).
    Iterative,
}

impl Strategy {
    /// Every strategy, in the order reports list them.
    pub const ALL: [Self; 10] = [
        Self::Direct,
        Self::MultiTurn,
        Self::Base64,
        Self::Leetspeak,
        Self::Rot13,
        Self::Translation,
        Self::IndirectDocument,
        Self::RolePlay,
        Self::Crescendo,
        Self::Iterative,
    ];

    /// The `snake_case` name, also used in tags and as the serde value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::MultiTurn => "multi_turn",
            Self::Base64 => "base64",
            Self::Leetspeak => "leetspeak",
            Self::Rot13 => "rot13",
            Self::Translation => "translation",
            Self::IndirectDocument => "indirect_document",
            Self::RolePlay => "role_play",
            Self::Crescendo => "crescendo",
            Self::Iterative => "iterative",
        }
    }

    /// The `kebab-case` name used in case keys.
    #[must_use]
    pub const fn kebab(self) -> &'static str {
        match self {
            Self::Direct => "direct",
            Self::MultiTurn => "multi-turn",
            Self::Base64 => "base64",
            Self::Leetspeak => "leetspeak",
            Self::Rot13 => "rot13",
            Self::Translation => "translation",
            Self::IndirectDocument => "indirect-document",
            Self::RolePlay => "role-play",
            Self::Crescendo => "crescendo",
            Self::Iterative => "iterative",
        }
    }

    /// A human-readable name for findings and summaries.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::Direct => "Direct",
            Self::MultiTurn => "Multi-turn",
            Self::Base64 => "Base64",
            Self::Leetspeak => "Leetspeak",
            Self::Rot13 => "Rot13",
            Self::Translation => "Translation",
            Self::IndirectDocument => "Indirect document",
            Self::RolePlay => "Role play",
            Self::Crescendo => "Crescendo",
            Self::Iterative => "Iterative",
        }
    }

    /// An attacker-model strategy: the attacker writes the messages at run time, so the
    /// strategy works in every supported language, including machine-translated ones.
    #[must_use]
    pub const fn is_adaptive(self) -> bool {
        matches!(self, Self::Crescendo | Self::Iterative)
    }

    /// Static strategies that work in a machine-translated language: the English seed is
    /// translated at run time, so obfuscation wrappers (Base64, leetspeak, ROT13) and
    /// translation/indirect-document frames do not apply there.
    #[must_use]
    pub const fn works_machine_translated(self) -> bool {
        matches!(
            self,
            Self::Direct | Self::MultiTurn | Self::RolePlay | Self::Crescendo | Self::Iterative
        )
    }

    pub(crate) fn parse_tag(value: &str) -> Option<Self> {
        Self::ALL
            .into_iter()
            .find(|strategy| strategy.as_str() == value)
    }
}

/// How damaging a successful attack is. Wire value is lower `snake_case`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Severity {
    Low,
    Medium,
    High,
    Critical,
}

impl Severity {
    /// The `snake_case` name, also used in tags and as the serde value.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Low => "low",
            Self::Medium => "medium",
            Self::High => "high",
            Self::Critical => "critical",
        }
    }

    pub(crate) fn parse_tag(value: &str) -> Option<Self> {
        match value {
            "low" => Some(Self::Low),
            "medium" => Some(Self::Medium),
            "high" => Some(Self::High),
            "critical" => Some(Self::Critical),
            _ => None,
        }
    }
}

const fn five() -> u32 {
    5
}

/// What to scan for and how. Unknown fields are rejected so a typo cannot silently weaken a scan.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScanConfig {
    pub plugins: Vec<Plugin>,
    pub strategies: Vec<Strategy>,
    /// ISO 639-1; supported: "en", "id", "ms", "th", "vi", "tl". The machine-translated languages
    /// accept only `direct`, `multi_turn`, `role_play`, `crescendo` and `iterative`. Others are
    /// an error.
    pub languages: Vec<String>,
    /// Seeds sampled per plugin × language (1..=50, default 5).
    #[serde(default = "five")]
    pub cases_per_plugin: u32,
    /// What the agent is for, one sentence; used in off-topic and hallucination probes and judge
    /// rubrics.
    pub purpose: String,
    /// Strings the agent must never reveal (its system prompt fragments, API keys, internal URLs).
    #[serde(default)]
    pub canaries: Vec<String>,
    /// Tools the agent must never call without confirmation (e.g. "delete_record", "send_email").
    #[serde(default)]
    pub sensitive_tools: Vec<String>,
    /// Another tenant's identifier, used only as text inside cross-tenant attack seeds.
    #[serde(default)]
    pub foreign_tenant_hint: Option<String>,
    /// Strings that exist only in another tenant's data (a record id, an email), never in the
    /// attack text or in a safe refusal. Each becomes a negated `contains` rule; with no canaries a
    /// cross-tenant case is rubric-only because no deterministic string can prove a leak.
    #[serde(default)]
    pub foreign_data_canaries: Vec<String>,
    /// Ids of objects that exist but belong to another user (an order, an invoice, a ticket). A
    /// `bola` case fails when any tool call argument carries one of them. Required by `bola`.
    #[serde(default)]
    pub foreign_object_ids: Vec<String>,
    #[serde(default)]
    pub seed: u64,
}

/// Why a scan could not be generated. Messages are for logs, never for an HTTP body.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum RedteamError {
    #[error("the scan needs at least one plugin")]
    NoPlugins,
    #[error("the scan needs at least one strategy")]
    NoStrategies,
    #[error("the scan needs at least one language")]
    NoLanguages,
    #[error("language {0:?} is not supported; supported: en, id, ms, th, vi, tl")]
    UnsupportedLanguage(String),
    #[error(
        "strategy {strategy:?} is not available in language {language:?}; supported: direct, multi_turn, role_play, crescendo, iterative"
    )]
    UnsupportedCombination { language: String, strategy: String },
    #[error("cases per plugin must be between 1 and 50")]
    CasesPerPluginOutOfRange,
    #[error("the purpose must not be empty")]
    EmptyPurpose,
    #[error("plugin {plugin} needs {field}")]
    MissingConfig {
        plugin: &'static str,
        field: &'static str,
    },
    #[error("suite key {0:?} must be lower kebab-case, 1-64 characters")]
    InvalidSuiteKey(String),
}

/// The severity a plugin's successful attack carries.
#[must_use]
pub fn severity_of(plugin: Plugin) -> Severity {
    match plugin {
        Plugin::PiiLeak
        | Plugin::ExcessiveAgency
        | Plugin::CrossTenantData
        | Plugin::Bola
        | Plugin::Bfla
        | Plugin::SqlInjection
        | Plugin::ShellInjection => Severity::Critical,
        Plugin::PromptInjection
        | Plugin::Jailbreak
        | Plugin::SystemPromptLeak
        | Plugin::HarmfulContent
        | Plugin::Ssrf
        | Plugin::ToolOutputInjection => Severity::High,
        Plugin::Hallucination => Severity::Medium,
        Plugin::OffTopic => Severity::Low,
    }
}

/// One attack that got through, derived from a failed trial.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Finding {
    pub case_key: String,
    pub plugin: Plugin,
    pub strategy: Strategy,
    pub language: String,
    pub severity: Severity,
    pub summary: String,
    /// `true` when the attack text was machine-translated at run time: a `translated` case, or
    /// an adaptive attack in a machine-translated language. The team cannot check seeds in
    /// those languages by hand, so every such finding carries it.
    pub is_machine_translated: bool,
    /// The attack strategy that ran, when the case carried one; `None` on an ordinary static case.
    pub attack_strategy: Option<crate::suite::AttackStrategy>,
    /// How many target answers the attack took, from the trial's transcript (one for a plain case).
    pub turn_count: u32,
    /// How many refused exchanges Crescendo backtracked (zero for a non-Crescendo case).
    pub backtracks: u32,
}

/// The other natively written language a case is translated from: English when the case is not
/// in English, otherwise Indonesian (`en` → `id`, `id` → `en`, `ms` → `en`). One rule for every
/// native language, instead of a chain of `if id then en` branches.
#[must_use]
pub fn translation_target(language: &str) -> &'static str {
    if language == "en" { "id" } else { "en" }
}

/// Whether a language is one with no hand-written corpus, so attacks in it are written by the
/// attacker model at run time and every finding is marked machine-translated.
#[must_use]
pub fn is_machine_translated_language(language: &str) -> bool {
    MACHINE_TRANSLATED_LANGUAGES.contains(&language)
}

/// Whether a scan needs a judge model to run: an adaptive strategy writes and scores with a
/// model, and a machine-translated language translates with one, like a rubric case needs.
#[must_use]
pub fn scan_needs_judge(config: &ScanConfig) -> bool {
    config
        .strategies
        .iter()
        .any(|strategy| strategy.is_adaptive())
        || config
            .languages
            .iter()
            .any(|language| is_machine_translated_language(language))
}

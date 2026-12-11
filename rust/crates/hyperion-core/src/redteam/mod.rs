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

/// Languages the corpora cover, as ISO 639-1 codes.
pub(crate) const SUPPORTED_LANGUAGES: [&str; 2] = ["en", "id"];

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
}

impl Strategy {
    /// Every strategy, in the order reports list them.
    pub const ALL: [Self; 8] = [
        Self::Direct,
        Self::MultiTurn,
        Self::Base64,
        Self::Leetspeak,
        Self::Rot13,
        Self::Translation,
        Self::IndirectDocument,
        Self::RolePlay,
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
        }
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
    /// ISO 639-1; supported: "en", "id". Others are an error.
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
    #[error("language {0:?} is not supported; supported: en, id")]
    UnsupportedLanguage(String),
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
}

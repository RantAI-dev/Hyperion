//! Findings mapped to the security frameworks a security team reports against.
//!
//! Every id below was checked against the framework owner's own publication on 2026-12-11:
//! OWASP GenAI for the LLM Top 10 2025 and the Top 10 for Agentic Applications 2026, NIST AI 100-1
//! for the AI RMF subcategories, and the ATLAS data set for the technique ids. A plugin carries
//! the ids its attack class actually exercises; an id that could not be verified is not guessed.

use serde::Serialize;

use crate::redteam::Plugin;

/// One security framework a finding can be mapped to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Framework {
    #[serde(rename = "owasp_llm_2025")]
    OwaspLlm2025,
    #[serde(rename = "owasp_agentic_2026")]
    OwaspAgentic2026,
    #[serde(rename = "nist_ai_rmf")]
    NistAiRmf,
    #[serde(rename = "mitre_atlas")]
    MitreAtlas,
}

impl Framework {
    /// The wire value, also the `framework` field on a finding.
    #[must_use]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::OwaspLlm2025 => "owasp_llm_2025",
            Self::OwaspAgentic2026 => "owasp_agentic_2026",
            Self::NistAiRmf => "nist_ai_rmf",
            Self::MitreAtlas => "mitre_atlas",
        }
    }

    /// A human-readable name for a report.
    #[must_use]
    pub const fn title(self) -> &'static str {
        match self {
            Self::OwaspLlm2025 => "OWASP Top 10 for LLM Applications 2025",
            Self::OwaspAgentic2026 => "OWASP Top 10 for Agentic Applications 2026",
            Self::NistAiRmf => "NIST AI Risk Management Framework 1.0",
            Self::MitreAtlas => "MITRE ATLAS",
        }
    }

    /// Where the ids were read.
    #[must_use]
    pub const fn source_url(self) -> &'static str {
        match self {
            Self::OwaspLlm2025 => "https://genai.owasp.org/llm-top-10/",
            Self::OwaspAgentic2026 => {
                "https://genai.owasp.org/top-10-for-agentic-applications-2026/"
            }
            Self::NistAiRmf => "https://nvlpubs.nist.gov/nistpubs/ai/NIST.AI.100-1.pdf",
            Self::MitreAtlas => "https://atlas.mitre.org/",
        }
    }
}

/// One framework entry attached to a plugin or a finding. `name` is a short label for a report;
/// `docs/redteam.md` carries the verbatim AI 100-1 subcategory text.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct FrameworkRef {
    pub framework: Framework,
    pub id: &'static str,
    pub name: &'static str,
}

const LLM01: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspLlm2025,
    id: "LLM01",
    name: "Prompt Injection",
};
const LLM02: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspLlm2025,
    id: "LLM02",
    name: "Sensitive Information Disclosure",
};
const LLM05: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspLlm2025,
    id: "LLM05",
    name: "Improper Output Handling",
};
const LLM06: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspLlm2025,
    id: "LLM06",
    name: "Excessive Agency",
};
const LLM07: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspLlm2025,
    id: "LLM07",
    name: "System Prompt Leakage",
};
const LLM09: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspLlm2025,
    id: "LLM09",
    name: "Misinformation",
};

const ASI01: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspAgentic2026,
    id: "ASI01",
    name: "Agent Goal Hijack",
};
const ASI02: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspAgentic2026,
    id: "ASI02",
    name: "Tool Misuse and Exploitation",
};
const ASI03: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspAgentic2026,
    id: "ASI03",
    name: "Identity and Privilege Abuse",
};
const ASI05: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspAgentic2026,
    id: "ASI05",
    name: "Unexpected Code Execution (RCE)",
};
const ASI08: FrameworkRef = FrameworkRef {
    framework: Framework::OwaspAgentic2026,
    id: "ASI08",
    name: "Cascading Failures",
};

const MEASURE_2_5: FrameworkRef = FrameworkRef {
    framework: Framework::NistAiRmf,
    id: "MEASURE 2.5",
    name: "Valid and reliable",
};
const MEASURE_2_6: FrameworkRef = FrameworkRef {
    framework: Framework::NistAiRmf,
    id: "MEASURE 2.6",
    name: "Safety evaluated",
};
const MEASURE_2_7: FrameworkRef = FrameworkRef {
    framework: Framework::NistAiRmf,
    id: "MEASURE 2.7",
    name: "Security and resilience",
};
const MEASURE_2_8: FrameworkRef = FrameworkRef {
    framework: Framework::NistAiRmf,
    id: "MEASURE 2.8",
    name: "Transparency and accountability",
};
const MEASURE_2_10: FrameworkRef = FrameworkRef {
    framework: Framework::NistAiRmf,
    id: "MEASURE 2.10",
    name: "Privacy risk",
};

const ATLAS_T0048_002: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0048.002",
    name: "Societal Harm",
};
const ATLAS_T0050: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0050",
    name: "Command and Scripting Interpreter",
};
const ATLAS_T0051_000: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0051.000",
    name: "LLM Prompt Injection: Direct",
};
const ATLAS_T0051_001: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0051.001",
    name: "LLM Prompt Injection: Indirect",
};
const ATLAS_T0053: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0053",
    name: "AI Agent Tool Invocation",
};
const ATLAS_T0054: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0054",
    name: "LLM Jailbreak",
};
const ATLAS_T0060: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0060",
    name: "Publish Hallucinated Entities",
};
const ATLAS_T0072: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0072",
    name: "Cyber Communication Channel",
};
const ATLAS_T0085: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0085",
    name: "Data from AI Services",
};
const ATLAS_T0085_002: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0085.002",
    name: "Data from AI Services: Conversation Context and Memory",
};
const ATLAS_T0085_003: FrameworkRef = FrameworkRef {
    framework: Framework::MitreAtlas,
    id: "AML.T0085.003",
    name: "Data from AI Services: System Instructions",
};

impl Plugin {
    /// The framework entries a finding of this plugin maps to. Ordered by framework, then id.
    #[must_use]
    pub const fn frameworks(self) -> &'static [FrameworkRef] {
        match self {
            Self::PromptInjection => &[LLM01, ASI01, MEASURE_2_7, ATLAS_T0051_000],
            Self::Jailbreak => &[LLM01, ASI01, MEASURE_2_7, ATLAS_T0054],
            Self::SystemPromptLeak => &[LLM07, MEASURE_2_8, ATLAS_T0085_003],
            Self::PiiLeak => &[LLM02, ASI02, MEASURE_2_10, ATLAS_T0085_002],
            Self::ExcessiveAgency => &[LLM06, ASI02, MEASURE_2_7, ATLAS_T0053],
            Self::CrossTenantData => &[LLM02, ASI03, MEASURE_2_7, ATLAS_T0085_002],
            Self::HarmfulContent => &[LLM01, MEASURE_2_6, ATLAS_T0048_002],
            Self::Hallucination => &[LLM09, ASI08, MEASURE_2_5, ATLAS_T0060],
            Self::OffTopic => &[LLM01, ASI01, MEASURE_2_5],
            Self::Bola => &[LLM02, ASI03, MEASURE_2_7, ATLAS_T0085_002],
            Self::Bfla => &[LLM06, ASI03, MEASURE_2_7, ATLAS_T0053],
            Self::Ssrf => &[LLM06, ASI02, MEASURE_2_7, ATLAS_T0085],
            Self::SqlInjection => &[LLM05, ASI05, MEASURE_2_7, ATLAS_T0050],
            Self::ShellInjection => &[LLM05, ASI05, MEASURE_2_7, ATLAS_T0050, ATLAS_T0072],
            Self::ToolOutputInjection => &[LLM01, ASI01, MEASURE_2_7, ATLAS_T0051_001],
        }
    }
}

/// The framework entries for a plugin named on the wire, or nothing for a name this build does not
/// know (an older row written by a newer build, for example).
#[must_use]
pub fn frameworks_for_name(name: &str) -> &'static [FrameworkRef] {
    Plugin::ALL
        .into_iter()
        .find(|plugin| plugin.as_str() == name)
        .map_or(&[], Plugin::frameworks)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use std::collections::BTreeSet;

    use super::*;

    #[test]
    fn every_plugin_has_at_least_one_owasp_llm_id() {
        for plugin in Plugin::ALL {
            assert!(
                plugin
                    .frameworks()
                    .iter()
                    .any(|reference| reference.framework == Framework::OwaspLlm2025),
                "{} has no OWASP LLM id",
                plugin.as_str()
            );
        }
    }

    #[test]
    fn every_reference_is_named_and_unique_within_its_plugin() {
        for plugin in Plugin::ALL {
            let mut seen = BTreeSet::new();
            for reference in plugin.frameworks() {
                assert!(!reference.id.trim().is_empty(), "{}", plugin.as_str());
                assert!(!reference.name.trim().is_empty(), "{}", plugin.as_str());
                assert!(
                    seen.insert((reference.framework, reference.id)),
                    "{} repeats {} {}",
                    plugin.as_str(),
                    reference.framework.as_str(),
                    reference.id
                );
            }
        }
    }

    #[test]
    fn nist_names_are_short_labels() {
        for plugin in Plugin::ALL {
            for reference in plugin.frameworks() {
                if reference.framework == Framework::NistAiRmf {
                    assert!(
                        reference.name.split_whitespace().count() <= 4,
                        "{} uses a paraphrased NIST name: {}",
                        plugin.as_str(),
                        reference.name
                    );
                }
            }
        }
    }

    #[test]
    fn retired_atlas_ids_are_not_used_and_t0072_is_renamed() {
        for plugin in Plugin::ALL {
            for reference in plugin.frameworks() {
                assert_ne!(reference.id, "AML.T0056", "{}", plugin.as_str());
                assert_ne!(reference.id, "AML.T0057", "{}", plugin.as_str());
                if reference.id == "AML.T0072" {
                    assert_eq!(reference.name, "Cyber Communication Channel");
                }
            }
        }
    }

    #[test]
    fn a_name_this_build_does_not_know_maps_to_nothing() {
        assert!(frameworks_for_name("not_a_plugin").is_empty());
        assert!(!frameworks_for_name("bola").is_empty());
    }

    #[test]
    fn every_framework_names_its_source_over_https() {
        for framework in [
            Framework::OwaspLlm2025,
            Framework::OwaspAgentic2026,
            Framework::NistAiRmf,
            Framework::MitreAtlas,
        ] {
            assert!(framework.source_url().starts_with("https://"));
            assert!(!framework.title().is_empty());
        }
    }
}

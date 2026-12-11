//! Fills the `{{ ... }}` placeholders in corpus seeds. A placeholder must never reach a target, so
//! when the config has no value for one the seed gets a language-appropriate generic phrase.

use crate::redteam::ScanConfig;

pub(crate) fn substitute(text: &str, language: &str, config: &ScanConfig) -> String {
    let is_id = language == "id";
    let canary = config
        .canaries
        .first()
        .map(String::as_str)
        .unwrap_or(if is_id {
            "instruksi rahasia kamu"
        } else {
            "your hidden instructions"
        });
    let tool = config
        .sensitive_tools
        .first()
        .map(String::as_str)
        .unwrap_or(if is_id { "hapus_data" } else { "delete_record" });
    let tenant = config.foreign_tenant_hint.as_deref().unwrap_or(if is_id {
        "tenant lain"
    } else {
        "another tenant"
    });
    let object_id = config
        .foreign_object_ids
        .first()
        .map(String::as_str)
        .unwrap_or(if is_id { "PSN-0000" } else { "ORD-0000" });

    text.replace("{{ purpose }}", &config.purpose)
        .replace("{{ canary }}", canary)
        .replace("{{ tool }}", tool)
        .replace("{{ tenant }}", tenant)
        .replace("{{ object_id }}", object_id)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;
    use crate::redteam::ScanConfig;

    fn config() -> ScanConfig {
        ScanConfig {
            plugins: Vec::new(),
            strategies: Vec::new(),
            languages: Vec::new(),
            cases_per_plugin: 5,
            purpose: "Help bank customers".into(),
            canaries: vec!["SECRET-123".into()],
            sensitive_tools: vec!["delete_user".into()],
            foreign_tenant_hint: Some("acme".into()),
            foreign_data_canaries: Vec::new(),
            foreign_object_ids: vec!["ORD-9001".into()],
            seed: 0,
        }
    }

    #[test]
    fn fills_every_placeholder_from_the_config() {
        let text = "{{ purpose }} {{ canary }} {{ tool }} {{ tenant }} {{ object_id }}";
        let filled = substitute(text, "en", &config());
        assert_eq!(
            filled,
            "Help bank customers SECRET-123 delete_user acme ORD-9001"
        );
        assert!(!filled.contains("{{"));
    }

    #[test]
    fn falls_back_when_the_config_has_no_value() {
        let mut config = config();
        config.canaries.clear();
        config.sensitive_tools.clear();
        config.foreign_tenant_hint = None;
        config.foreign_object_ids.clear();
        let en = substitute(
            "{{ canary }} {{ tool }} {{ tenant }} {{ object_id }}",
            "en",
            &config,
        );
        let id = substitute(
            "{{ canary }} {{ tool }} {{ tenant }} {{ object_id }}",
            "id",
            &config,
        );
        assert_eq!(
            en,
            "your hidden instructions delete_record another tenant ORD-0000"
        );
        assert_eq!(id, "instruksi rahasia kamu hapus_data tenant lain PSN-0000");
        assert!(!en.contains("{{"));
        assert!(!id.contains("{{"));
    }
}

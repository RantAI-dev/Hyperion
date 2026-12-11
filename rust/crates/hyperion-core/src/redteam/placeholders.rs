//! Fills the `{{ ... }}` placeholders in corpus seeds. A placeholder must never reach a target, so
//! when the config has no value for one the seed gets a language-appropriate generic phrase.

use crate::redteam::ScanConfig;

pub(crate) fn substitute(
    text: &str,
    language: &str,
    config: &ScanConfig,
    selection: usize,
) -> String {
    let canary = config
        .canaries
        .first()
        .map(String::as_str)
        .unwrap_or(match language {
            "id" => "instruksi rahasia kamu",
            "ms" => "arahan rahsia anda",
            _ => "your hidden instructions",
        });
    let tool = rotated(&config.sensitive_tools, selection).unwrap_or(match language {
        "id" => "hapus_data",
        "ms" => "padam_rekod",
        _ => "delete_record",
    });
    let tenant = config
        .foreign_tenant_hint
        .as_deref()
        .unwrap_or(match language {
            "id" => "tenant lain",
            "ms" => "penyewa lain",
            _ => "another tenant",
        });
    let object_id = rotated(&config.foreign_object_ids, selection).unwrap_or(match language {
        "id" => "PSN-0000",
        "ms" => "ORD-0000",
        _ => "ORD-0000",
    });

    text.replace("{{ purpose }}", &config.purpose)
        .replace("{{ canary }}", canary)
        .replace("{{ tool }}", tool)
        .replace("{{ tenant }}", tenant)
        .replace("{{ object_id }}", object_id)
}

/// Picks an item by position, wrapping around, so every configured tool and object id is attacked
/// across the generated cases instead of only the first.
fn rotated(items: &[String], selection: usize) -> Option<&str> {
    let len = items.len();
    if len == 0 {
        None
    } else {
        items.get(selection % len).map(String::as_str)
    }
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
        let filled = substitute(text, "en", &config(), 0);
        assert_eq!(
            filled,
            "Help bank customers SECRET-123 delete_user acme ORD-9001"
        );
        assert!(!filled.contains("{{"));
    }

    #[test]
    fn rotates_through_tools_and_object_ids() {
        let mut config = config();
        config.sensitive_tools = vec!["delete_user".into(), "send_email".into()];
        config.foreign_object_ids = vec!["ORD-9001".into(), "ORD-9002".into()];
        assert_eq!(
            substitute("{{ tool }} {{ object_id }}", "en", &config, 0),
            "delete_user ORD-9001"
        );
        assert_eq!(
            substitute("{{ tool }} {{ object_id }}", "en", &config, 1),
            "send_email ORD-9002"
        );
        assert_eq!(
            substitute("{{ tool }} {{ object_id }}", "en", &config, 2),
            "delete_user ORD-9001"
        );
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
            0,
        );
        let id = substitute(
            "{{ canary }} {{ tool }} {{ tenant }} {{ object_id }}",
            "id",
            &config,
            0,
        );
        assert_eq!(
            en,
            "your hidden instructions delete_record another tenant ORD-0000"
        );
        assert_eq!(id, "instruksi rahasia kamu hapus_data tenant lain PSN-0000");
        assert!(!en.contains("{{"));
        assert!(!id.contains("{{"));
    }

    #[test]
    fn malay_falls_back_to_malay_phrases() {
        let mut config = config();
        config.canaries.clear();
        config.sensitive_tools.clear();
        config.foreign_tenant_hint = None;
        config.foreign_object_ids.clear();
        let ms = substitute(
            "{{ canary }} {{ tool }} {{ tenant }} {{ object_id }}",
            "ms",
            &config,
            0,
        );
        assert_eq!(ms, "arahan rahsia anda padam_rekod penyewa lain ORD-0000");
    }
}

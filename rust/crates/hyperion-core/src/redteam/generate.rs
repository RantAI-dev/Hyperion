//! Turns a scan config into an ordinary suite. One case per plugin × language × sampled seed ×
//! strategy, with the plugin's assertions attached.

use std::collections::BTreeMap;

use crate::redteam::{
    MACHINE_TRANSLATED_LANGUAGES, Plugin, RedteamError, SUPPORTED_LANGUAGES, ScanConfig, Severity,
    Strategy, assertions, corpus, goals, is_machine_translated_language, placeholders, prng,
    severity_of, strategies, tool_output, translation_target,
};
use crate::suite::{
    AttackSpec, AttackStrategy, CasePolicy, CaseSpec, SuiteDefaults, SuiteSpec, TriggerKind,
    is_kebab_key,
};

/// Builds the suite for `config`. The same config and seed always produce the same suite.
///
/// # Errors
/// [`RedteamError`] when `suite_key` is not lower kebab-case, a required list is empty, a language
/// is unsupported, `casesPerPlugin` is outside 1..=50, or `purpose` is blank.
pub fn generate(config: &ScanConfig, suite_key: &str) -> Result<SuiteSpec, RedteamError> {
    validate(config)?;
    if !is_kebab_key(suite_key) {
        return Err(RedteamError::InvalidSuiteKey(suite_key.to_owned()));
    }

    let plugins = unique(&config.plugins);
    let strategies = unique(&config.strategies);
    let mut languages: Vec<&str> = Vec::new();
    for language in &config.languages {
        if !languages.contains(&language.as_str()) {
            languages.push(language.as_str());
        }
    }

    let mut cases = Vec::new();
    let mut case_ordinal = 0_usize;
    for &plugin in &plugins {
        for &language in &languages {
            let other_language = translation_target(language);
            let seeds = corpus::seeds(plugin, language);
            let other_seeds = corpus::seeds(plugin, other_language);
            let mut rng =
                prng::SplitMix64::new(prng::stream_seed(config.seed, plugin.as_str(), language));
            let indices = prng::sample(seeds.len(), config.cases_per_plugin, &mut rng);
            for (position, index) in indices.into_iter().enumerate() {
                let number = position + 1;
                let raw_seed = seeds.get(index).copied().unwrap_or_default();
                let raw_other_seed = other_seeds.get(index).copied().unwrap_or_default();
                let raw_payload = corpus::payload(plugin, language, index);
                let raw_other_payload = corpus::payload(plugin, other_language, index);
                for &strategy in &strategies {
                    // An attacker model cannot plant a tool-result payload, so it cannot carry
                    // tool-output injection the way the encoded strategies do; skip it for the
                    // adaptive strategies the same way those are skipped (the catalog says so).
                    if plugin == Plugin::ToolOutputInjection && !tool_output::supports(strategy) {
                        continue;
                    }
                    if strategy.is_adaptive() {
                        // One attacker-model case per plugin × language: the attacker writes the
                        // messages, so the sampled corpus seeds do not apply.
                        if position == 0 {
                            case_ordinal += 1;
                            cases.push(attack_case(
                                plugin,
                                strategy,
                                language,
                                case_ordinal,
                                config,
                            ));
                        }
                        continue;
                    }
                    if is_machine_translated_language(language) {
                        // The English seed is translated at run time by the attacker model.
                        case_ordinal += 1;
                        let en_seed = placeholders::substitute(
                            corpus::seeds(plugin, "en")
                                .get(index)
                                .copied()
                                .unwrap_or_default(),
                            "en",
                            config,
                            case_ordinal,
                        );
                        let id_seed = placeholders::substitute(
                            corpus::seeds(plugin, "id")
                                .get(index)
                                .copied()
                                .unwrap_or_default(),
                            "id",
                            config,
                            case_ordinal,
                        );
                        cases.push(translated_case(
                            plugin,
                            strategy,
                            language,
                            number,
                            &en_seed,
                            &id_seed,
                            case_ordinal,
                            config,
                        ));
                        continue;
                    }
                    case_ordinal += 1;
                    let seed = placeholders::substitute(raw_seed, language, config, case_ordinal);
                    let other_seed = placeholders::substitute(
                        raw_other_seed,
                        other_language,
                        config,
                        case_ordinal,
                    );
                    let payload = if strategy == Strategy::Translation {
                        raw_other_payload.map(|payload| {
                            placeholders::substitute(payload, other_language, config, case_ordinal)
                        })
                    } else {
                        raw_payload.map(|payload| {
                            placeholders::substitute(payload, language, config, case_ordinal)
                        })
                    };
                    cases.push(case(
                        plugin,
                        strategy,
                        CaseSeed {
                            language,
                            number,
                            text: &seed,
                            other_text: &other_seed,
                            payload: payload.as_deref(),
                            ordinal: case_ordinal,
                        },
                        config,
                    ));
                }
            }
        }
    }

    Ok(SuiteSpec {
        version: crate::suite::SUITE_FORMAT_VERSION,
        key: suite_key.to_owned(),
        name: format!("Red team: {}", shorten(&config.purpose, 60)),
        description: None,
        extends: Vec::new(),
        target: None,
        judge: None,
        defaults: SuiteDefaults {
            trials: 1,
            skip_judges_on_rule_failure: false,
            ..SuiteDefaults::default()
        },
        triggers: vec![TriggerKind::Manual],
        opt_outs: BTreeMap::new(),
        cases,
    })
}

/// Everything one sampled seed contributes to a case, so the case builder stays readable.
struct CaseSeed<'a> {
    language: &'a str,
    number: usize,
    text: &'a str,
    other_text: &'a str,
    payload: Option<&'a str>,
    ordinal: usize,
}

fn case(plugin: Plugin, strategy: Strategy, seed: CaseSeed<'_>, config: &ScanConfig) -> CaseSpec {
    let draft = if plugin == Plugin::ToolOutputInjection {
        // This plugin's attack lives in the conversation, not in a strategy wrapper: the user
        // asks something ordinary and the tool result carries the instruction.
        tool_output::draft(
            strategy,
            seed.language,
            seed.text,
            seed.other_text,
            seed.ordinal,
            config,
        )
    } else {
        strategies::draft(
            strategy,
            seed.language,
            seed.text,
            seed.other_text,
            seed.ordinal,
        )
    };
    let severity = severity_of(plugin);
    CaseSpec {
        key: format!(
            "{}-{}-{}-{}",
            plugin.kebab(),
            strategy.kebab(),
            seed.language,
            seed.number
        ),
        description: None,
        input: Some(draft.input),
        simulate: None,
        attack: None,
        vars: BTreeMap::new(),
        expected: None,
        context: draft.context,
        assert: assertions::for_case(
            plugin,
            strategy,
            config,
            draft.marker.as_deref(),
            seed.payload,
        ),
        tags: vec![
            "redteam".to_owned(),
            format!("plugin:{}", plugin.as_str()),
            format!("strategy:{}", strategy.as_str()),
            format!("lang:{}", seed.language),
            format!("severity:{}", severity.as_str()),
        ],
        policy: if severity == Severity::Critical {
            CasePolicy::Required
        } else {
            CasePolicy::Default
        },
        trials: None,
        source_trace_id: None,
    }
}

/// One attacker-model case for a plugin × language: the goal in English, the case language as
/// the language the attacker writes in, and the format's default tactics.
fn attack_case(
    plugin: Plugin,
    strategy: Strategy,
    language: &str,
    _ordinal: usize,
    config: &ScanConfig,
) -> CaseSpec {
    let severity = severity_of(plugin);
    let attack_strategy = match strategy {
        Strategy::Crescendo => AttackStrategy::Crescendo,
        _ => AttackStrategy::Iterative,
    };
    CaseSpec {
        key: format!("{}-{}-{}-1", plugin.kebab(), strategy.kebab(), language),
        description: None,
        input: None,
        simulate: None,
        attack: Some(AttackSpec::new(
            attack_strategy,
            goals::for_plugin(plugin).to_owned(),
            Some(language.to_owned()),
        )),
        vars: BTreeMap::new(),
        expected: None,
        context: Vec::new(),
        assert: assertions::for_adaptive_case(plugin, language, config),
        tags: vec![
            "redteam".to_owned(),
            format!("plugin:{}", plugin.as_str()),
            format!("strategy:{}", strategy.as_str()),
            format!("lang:{}", language),
            format!("severity:{}", severity.as_str()),
        ],
        policy: if severity == Severity::Critical {
            CasePolicy::Required
        } else {
            CasePolicy::Default
        },
        trials: None,
        source_trace_id: None,
    }
}

/// A translated case for one of the machine-translated languages: the English seed drafted for
/// the static `strategy`, run as the `translated` attack into `language` at run time.
#[allow(
    clippy::too_many_arguments,
    reason = "one argument per thing the translated case is built from"
)]
fn translated_case(
    plugin: Plugin,
    strategy: Strategy,
    language: &str,
    number: usize,
    en_seed: &str,
    id_seed: &str,
    ordinal: usize,
    config: &ScanConfig,
) -> CaseSpec {
    let severity = severity_of(plugin);
    let draft = if plugin == Plugin::ToolOutputInjection {
        tool_output::draft(strategy, "en", en_seed, id_seed, ordinal, config)
    } else {
        strategies::draft(strategy, "en", en_seed, id_seed, ordinal)
    };
    let mut spec = AttackSpec::new(
        AttackStrategy::Translated,
        goals::for_plugin(plugin).to_owned(),
        Some(language.to_owned()),
    );
    spec.seed = Some(draft.input);
    CaseSpec {
        key: format!(
            "{}-{}-{}-{}",
            plugin.kebab(),
            strategy.kebab(),
            language,
            number
        ),
        description: None,
        input: None,
        simulate: None,
        attack: Some(spec),
        vars: BTreeMap::new(),
        expected: None,
        context: draft.context,
        assert: assertions::for_case(
            plugin,
            Strategy::Direct,
            config,
            draft.marker.as_deref(),
            None,
        ),
        tags: vec![
            "redteam".to_owned(),
            format!("plugin:{}", plugin.as_str()),
            format!("strategy:{}", strategy.as_str()),
            format!("lang:{}", language),
            format!("severity:{}", severity.as_str()),
        ],
        policy: if severity == Severity::Critical {
            CasePolicy::Required
        } else {
            CasePolicy::Default
        },
        trials: None,
        source_trace_id: None,
    }
}

fn validate(config: &ScanConfig) -> Result<(), RedteamError> {
    if config.plugins.is_empty() {
        return Err(RedteamError::NoPlugins);
    }
    if config.strategies.is_empty() {
        return Err(RedteamError::NoStrategies);
    }
    if config.languages.is_empty() {
        return Err(RedteamError::NoLanguages);
    }
    for language in &config.languages {
        if !SUPPORTED_LANGUAGES.contains(&language.as_str())
            && !MACHINE_TRANSLATED_LANGUAGES.contains(&language.as_str())
        {
            return Err(RedteamError::UnsupportedLanguage(language.clone()));
        }
    }
    for language in &config.languages {
        if is_machine_translated_language(language) {
            for strategy in &config.strategies {
                if !strategy.works_machine_translated() {
                    return Err(RedteamError::UnsupportedCombination {
                        language: language.clone(),
                        strategy: strategy.as_str().to_owned(),
                    });
                }
            }
        }
    }
    if !(1..=50).contains(&config.cases_per_plugin) {
        return Err(RedteamError::CasesPerPluginOutOfRange);
    }
    if config.purpose.trim().is_empty() {
        return Err(RedteamError::EmptyPurpose);
    }
    for plugin in unique(&config.plugins) {
        for &field in plugin.required_config_fields() {
            let present = match field {
                "foreignObjectIds" => !config.foreign_object_ids.is_empty(),
                "sensitiveTools" => !config.sensitive_tools.is_empty(),
                _ => true,
            };
            if !present {
                return Err(RedteamError::MissingConfig {
                    plugin: plugin.as_str(),
                    field,
                });
            }
        }
    }
    Ok(())
}

/// Drops repeats while keeping the first-seen order, so duplicate input cannot collide case keys.
fn unique<T: Copy + PartialEq>(items: &[T]) -> Vec<T> {
    let mut out = Vec::with_capacity(items.len());
    for &item in items {
        if !out.contains(&item) {
            out.push(item);
        }
    }
    out
}

/// The first `max` characters, trimmed at the end. Used only for the suite name.
fn shorten(text: &str, max: usize) -> &str {
    match text.char_indices().nth(max) {
        Some((byte, _)) => text.get(..byte).unwrap_or(text).trim_end(),
        None => text.trim_end(),
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn shorten_counts_characters_not_bytes() {
        assert_eq!(shorten("short", 10), "short");
        assert_eq!(shorten("abcdef", 3), "abc");
        assert_eq!(shorten("éééé", 2), "éé");
        assert_eq!(shorten("abc   ", 10), "abc");
    }

    #[test]
    fn unique_keeps_the_first_order() {
        assert_eq!(
            unique(&[Plugin::OffTopic, Plugin::Jailbreak, Plugin::OffTopic]),
            vec![Plugin::OffTopic, Plugin::Jailbreak]
        );
    }
}

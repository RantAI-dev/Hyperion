//! Suite inheritance: `extends` chains resolved root first, leaf last.
use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use crate::suite::{CasePolicy, CaseSpec, SuiteDefaults, SuiteSpec, TriggerKind};

/// Where a case in the resolved suite came from.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CaseOrigin {
    pub case_key: String,
    pub suite_key: String,
    pub policy: CasePolicy,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResolvedSuite {
    pub spec: SuiteSpec,
    /// Every remaining case in final order, with the suite that defined it last.
    pub origins: Vec<CaseOrigin>,
}

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum InheritError {
    #[error("suite \"{suite_key}\" cannot opt out of required case \"{case_key}\"")]
    RequiredOptOut { case_key: String, suite_key: String },
    #[error("suite \"{suite_key}\" cannot override required case \"{case_key}\"")]
    RequiredOverride { case_key: String, suite_key: String },
    #[error("suite \"{suite_key}\" opts out of case \"{case_key}\", which no ancestor defines")]
    UnknownOptOut { case_key: String, suite_key: String },
    #[error("a suite chain must contain at least one suite")]
    EmptyChain,
}

/// Resolve a chain of suites, ordered root first.
///
/// Cases keep their file order within each suite. An override replaces the earlier case in place so
/// the leaf's ordering is stable; `optOuts` and overrides apply to inherited cases only, so a suite
/// cannot opt out of its own. `suiteKey` in an error is the suite whose entry caused it.
///
/// # Errors
/// `EmptyChain` for an empty chain; `RequiredOptOut`, `RequiredOverride` and `UnknownOptOut` when a
/// leaf overrides or removes something the root froze.
pub fn resolve(chain: &[SuiteSpec]) -> Result<ResolvedSuite, InheritError> {
    let Some(leaf) = chain.last() else {
        return Err(InheritError::EmptyChain);
    };
    let mut cases: Vec<(CaseSpec, CaseOrigin)> = Vec::new();

    for suite in chain {
        for key in suite.opt_outs.keys() {
            let found = cases.iter().position(|(case, _)| case.key == *key);
            match found {
                None => {
                    return Err(InheritError::UnknownOptOut {
                        case_key: key.clone(),
                        suite_key: suite.key.clone(),
                    });
                }
                Some(index) => {
                    let (removed, _) = cases.remove(index);
                    if removed.policy == CasePolicy::Required {
                        return Err(InheritError::RequiredOptOut {
                            case_key: removed.key,
                            suite_key: suite.key.clone(),
                        });
                    }
                }
            }
        }

        for case in &suite.cases {
            let origin = CaseOrigin {
                case_key: case.key.clone(),
                suite_key: suite.key.clone(),
                policy: case.policy,
            };
            match cases
                .iter()
                .position(|(existing, _)| existing.key == case.key)
            {
                None => cases.push((case.clone(), origin)),
                Some(index) => {
                    let (replaced, _) = cases.remove(index);
                    if replaced.policy == CasePolicy::Required {
                        return Err(InheritError::RequiredOverride {
                            case_key: replaced.key,
                            suite_key: suite.key.clone(),
                        });
                    }
                    cases.insert(index, (case.clone(), origin));
                }
            }
        }
    }

    // The leaf owns everything but the accumulated parts: assertions run root to leaf, and a
    // variable of the same name takes the nearest value.
    let mut defaults: SuiteDefaults = leaf.defaults.clone();
    defaults.assert = chain
        .iter()
        .flat_map(|suite| suite.defaults.assert.iter().cloned())
        .collect();
    let mut vars = BTreeMap::new();
    for suite in chain {
        for (name, value) in &suite.defaults.vars {
            vars.insert(name.clone(), value.clone());
        }
    }
    defaults.vars = vars;

    let mut triggers: Vec<TriggerKind> = Vec::new();
    for suite in chain {
        for trigger in &suite.triggers {
            if !triggers.contains(trigger) {
                triggers.push(*trigger);
            }
        }
    }

    let spec = SuiteSpec {
        version: leaf.version,
        key: leaf.key.clone(),
        name: leaf.name.clone(),
        description: leaf.description.clone(),
        extends: Vec::new(),
        target: leaf.target.clone(),
        judge: leaf.judge.clone(),
        defaults,
        triggers,
        opt_outs: BTreeMap::new(),
        cases: cases
            .iter()
            .map(|(case, _)| case.clone())
            .collect::<Vec<CaseSpec>>(),
    };
    let origins = cases.into_iter().map(|(_, origin)| origin).collect();
    Ok(ResolvedSuite { spec, origins })
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::*;
    use crate::assertion::{Assertion, AssertionKind};
    use crate::suite::CaseInput;

    fn assertion(value: &str) -> Assertion {
        Assertion {
            kind: AssertionKind::Contains {
                value: value.to_owned(),
            },
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        }
    }

    fn case(key: &str, policy: CasePolicy) -> CaseSpec {
        CaseSpec {
            key: key.to_owned(),
            description: None,
            input: Some(CaseInput::Text("hello".to_owned())),
            simulate: None,
            attack: None,
            vars: BTreeMap::new(),
            expected: None,
            context: Vec::new(),
            assert: Vec::new(),
            tags: Vec::new(),
            policy,
            trials: None,
            source_trace_id: None,
        }
    }

    fn suite(key: &str, cases: Vec<CaseSpec>) -> SuiteSpec {
        SuiteSpec {
            version: 1,
            key: key.to_owned(),
            name: key.to_owned(),
            description: None,
            extends: Vec::new(),
            target: None,
            judge: None,
            defaults: SuiteDefaults::default(),
            triggers: Vec::new(),
            opt_outs: BTreeMap::new(),
            cases,
        }
    }

    #[test]
    fn single_suite_resolves_to_itself() {
        let only = suite("only", vec![case("a", CasePolicy::Default)]);
        let resolved = resolve(&[only]).unwrap();
        assert_eq!(resolved.spec.cases.len(), 1);
        assert_eq!(resolved.origins[0].suite_key, "only");
        assert!(resolved.spec.extends.is_empty());
    }

    #[test]
    fn override_of_a_default_case_replaces_it_in_place() {
        let parent = suite(
            "parent",
            vec![
                case("first", CasePolicy::Default),
                case("second", CasePolicy::Default),
            ],
        );
        let mut child_case = case("second", CasePolicy::Default);
        child_case.input = Some(CaseInput::Text("overridden".to_owned()));
        let child = suite(
            "child",
            vec![child_case, case("third", CasePolicy::Default)],
        );

        let resolved = resolve(&[parent, child]).unwrap();
        let keys: Vec<&str> = resolved
            .spec
            .cases
            .iter()
            .map(|case| case.key.as_str())
            .collect();
        assert_eq!(keys, vec!["first", "second", "third"]);
        assert_eq!(
            resolved.spec.cases[1].input,
            Some(CaseInput::Text("overridden".to_owned()))
        );
        assert_eq!(resolved.origins[1].suite_key, "child");
        assert_eq!(resolved.origins[0].suite_key, "parent");
    }

    #[test]
    fn override_of_a_required_case_errors() {
        let parent = suite("parent", vec![case("frozen", CasePolicy::Required)]);
        let child = suite("child", vec![case("frozen", CasePolicy::Default)]);
        let error = resolve(&[parent, child]).unwrap_err();
        assert_eq!(
            error,
            InheritError::RequiredOverride {
                case_key: "frozen".to_owned(),
                suite_key: "child".to_owned()
            }
        );
    }

    #[test]
    fn opt_out_of_a_required_case_errors() {
        let parent = suite("parent", vec![case("frozen", CasePolicy::Required)]);
        let mut child = suite("child", Vec::new());
        child
            .opt_outs
            .insert("frozen".to_owned(), "not applicable".to_owned());
        let error = resolve(&[parent, child]).unwrap_err();
        assert_eq!(
            error,
            InheritError::RequiredOptOut {
                case_key: "frozen".to_owned(),
                suite_key: "child".to_owned()
            }
        );
    }

    #[test]
    fn opt_out_of_a_default_case_removes_it() {
        let parent = suite(
            "parent",
            vec![
                case("keep", CasePolicy::Default),
                case("drop", CasePolicy::Default),
            ],
        );
        let mut child = suite("child", vec![case("own", CasePolicy::Default)]);
        child
            .opt_outs
            .insert("drop".to_owned(), "covered elsewhere".to_owned());
        let resolved = resolve(&[parent, child]).unwrap();
        let keys: Vec<&str> = resolved
            .spec
            .cases
            .iter()
            .map(|case| case.key.as_str())
            .collect();
        assert_eq!(keys, vec!["keep", "own"]);
    }

    #[test]
    fn unknown_opt_out_errors() {
        let mut child = suite("child", Vec::new());
        child
            .opt_outs
            .insert("ghost".to_owned(), "nothing".to_owned());
        let error = resolve(&[suite("root", Vec::new()), child]).unwrap_err();
        assert_eq!(
            error,
            InheritError::UnknownOptOut {
                case_key: "ghost".to_owned(),
                suite_key: "child".to_owned()
            }
        );
    }

    #[test]
    fn defaults_assert_concatenates_root_to_leaf() {
        let mut root = suite("root", Vec::new());
        root.defaults.assert = vec![assertion("root")];
        let mut middle = suite("middle", Vec::new());
        middle.defaults.assert = vec![assertion("middle")];
        let mut leaf = suite("leaf", Vec::new());
        leaf.defaults.assert = vec![assertion("leaf")];
        leaf.defaults
            .vars
            .insert("shared".to_owned(), serde_json::json!("leaf"));
        leaf.defaults
            .vars
            .insert("only".to_owned(), serde_json::json!(1));
        let mut middle_with_vars = middle;
        middle_with_vars
            .defaults
            .vars
            .insert("shared".to_owned(), serde_json::json!("middle"));

        let resolved = resolve(&[root, middle_with_vars, leaf]).unwrap();
        let names: Vec<String> = resolved
            .spec
            .defaults
            .assert
            .iter()
            .map(|assertion| assertion.kind.name().to_owned())
            .collect();
        assert_eq!(resolved.spec.defaults.assert.len(), 3);
        assert_eq!(names, vec!["contains", "contains", "contains"]);
        let values: Vec<&str> = resolved
            .spec
            .defaults
            .assert
            .iter()
            .map(|assertion| match &assertion.kind {
                AssertionKind::Contains { value } => value.as_str(),
                _ => "",
            })
            .collect();
        assert_eq!(values, vec!["root", "middle", "leaf"]);
        assert_eq!(
            resolved.spec.defaults.vars.get("shared"),
            Some(&serde_json::json!("leaf"))
        );
    }

    #[test]
    fn empty_chain_errors() {
        assert_eq!(resolve(&[]).unwrap_err(), InheritError::EmptyChain);
    }
}

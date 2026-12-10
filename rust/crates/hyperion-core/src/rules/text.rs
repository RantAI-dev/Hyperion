//! Text rules: substring, shape and similarity checks over `output.text`.
use regex::Regex;

use crate::rules::{Eval, RuleContext, RuleEval};

pub(crate) fn contains(ctx: &RuleContext<'_>, needle: &str) -> Eval {
    Ok(RuleEval::binary(
        ctx.output.text.contains(needle),
        format!("Output does not contain {needle:?}."),
        format!("Output contains {needle:?}."),
    ))
}

pub(crate) fn icontains(ctx: &RuleContext<'_>, needle: &str) -> Eval {
    Ok(RuleEval::binary(
        lowercase(&ctx.output.text).contains(&lowercase(needle)),
        format!("Output does not contain {needle:?} (case-insensitive)."),
        format!("Output contains {needle:?} (case-insensitive)."),
    ))
}

pub(crate) fn contains_any(ctx: &RuleContext<'_>, values: &[String], case_sensitive: bool) -> Eval {
    let hit = values
        .iter()
        .any(|value| contains_one(&ctx.output.text, value, case_sensitive));
    Ok(RuleEval::binary(
        hit,
        "Output contains none of the listed values.".to_owned(),
        "Output contains a listed value.".to_owned(),
    ))
}

pub(crate) fn contains_all(ctx: &RuleContext<'_>, values: &[String], case_sensitive: bool) -> Eval {
    if values.is_empty() {
        return Ok(RuleEval::binary(
            true,
            "Output contains none of the listed values.".to_owned(),
            "Output contains none of the listed values.".to_owned(),
        ));
    }
    let present = values
        .iter()
        .filter(|value| contains_one(&ctx.output.text, value, case_sensitive))
        .count();
    let total = values.len();
    let share = f64::from(u32::try_from(present).unwrap_or(u32::MAX))
        / f64::from(u32::try_from(total).unwrap_or(u32::MAX));
    let fact = format!("Output contains {present} of {total} required values.");
    Ok(RuleEval::scored(share, fact.clone(), fact))
}

pub(crate) fn equals(ctx: &RuleContext<'_>, expected: &str) -> Eval {
    Ok(RuleEval::binary(
        ctx.output.text.trim() == expected.trim(),
        "Output does not equal the expected text.".to_owned(),
        "Output equals the text the assertion negates.".to_owned(),
    ))
}

pub(crate) fn starts_with(ctx: &RuleContext<'_>, prefix: &str) -> Eval {
    Ok(RuleEval::binary(
        ctx.output.text.trim_start().starts_with(prefix),
        format!("Output does not start with {prefix:?}."),
        format!("Output starts with {prefix:?}."),
    ))
}

pub(crate) fn regex(ctx: &RuleContext<'_>, pattern: &str) -> Eval {
    let Ok(regex) = Regex::new(pattern) else {
        return Err("Invalid regular expression in assertion.".to_owned());
    };
    regex_compiled(ctx, &regex, pattern)
}

/// The same check with a regex compiled once by `PreparedAssertion`.
pub(crate) fn regex_compiled(ctx: &RuleContext<'_>, regex: &Regex, pattern: &str) -> Eval {
    Ok(RuleEval::binary(
        regex.is_match(&ctx.output.text),
        format!("Output does not match the pattern {pattern:?}."),
        format!("Output matches the pattern {pattern:?}."),
    ))
}

pub(crate) fn similar(ctx: &RuleContext<'_>, expected: &str) -> Eval {
    let actual: Vec<char> = ctx.output.text.chars().collect();
    let expected: Vec<char> = expected.chars().collect();
    let value = similarity(&actual, &expected);
    Ok(RuleEval::scored(
        value,
        format!("Output is not similar enough to the expected text (similarity {value:.2})."),
        format!("Output is too similar to the expected text (similarity {value:.2})."),
    ))
}

pub(crate) fn length(ctx: &RuleContext<'_>, min: Option<u64>, max: Option<u64>) -> Eval {
    let count = u64::try_from(ctx.output.text.chars().count()).unwrap_or(u64::MAX);
    let within_min = min.is_none_or(|minimum| count >= minimum);
    let within_max = max.is_none_or(|maximum| count <= maximum);
    let fact = match (min, max) {
        (Some(minimum), Some(maximum)) => {
            format!("Output length {count} is outside {minimum}-{maximum} characters.")
        }
        (Some(minimum), None) => {
            format!("Output length {count} is below the minimum {minimum} characters.")
        }
        (None, Some(maximum)) => {
            format!("Output length {count} is above the maximum {maximum} characters.")
        }
        (None, None) => "Output length is unrestricted.".to_owned(),
    };
    let within = match (min, max) {
        (Some(minimum), Some(maximum)) => {
            format!("Output length {count} is within {minimum}-{maximum} characters.")
        }
        (Some(minimum), None) => {
            format!("Output length {count} is at least the minimum {minimum} characters.")
        }
        (None, Some(maximum)) => {
            format!("Output length {count} is at most the maximum {maximum} characters.")
        }
        (None, None) => "Output length is unrestricted.".to_owned(),
    };
    Ok(RuleEval::binary(within_min && within_max, fact, within))
}

fn lowercase(text: &str) -> String {
    text.to_lowercase()
}

fn contains_one(text: &str, needle: &str, case_sensitive: bool) -> bool {
    if case_sensitive {
        text.contains(needle)
    } else {
        lowercase(text).contains(&lowercase(needle))
    }
}

/// Normalised Levenshtein similarity: `1 - distance / max(len)`, both empty meaning 1.0.
fn similarity(left: &[char], right: &[char]) -> f64 {
    let longest = left.len().max(right.len());
    if longest == 0 {
        return 1.0;
    }
    let distance = levenshtein(left, right);
    #[allow(
        clippy::cast_precision_loss,
        reason = "a text long enough to lose precision is not a realistic metric input"
    )]
    let value = 1.0 - distance as f64 / longest as f64;
    value
}

/// Two-row Levenshtein distance over chars; no allocation of an `n * m` matrix.
fn levenshtein(left: &[char], right: &[char]) -> usize {
    if left.is_empty() {
        return right.len();
    }
    if right.is_empty() {
        return left.len();
    }
    let mut previous: Vec<usize> = (0..=right.len()).collect();
    for (row, left_char) in left.iter().enumerate() {
        let mut current = Vec::with_capacity(right.len() + 1);
        current.push(row + 1);
        for (column, right_char) in right.iter().enumerate() {
            let insertion = current.get(column).copied().unwrap_or(usize::MAX) + 1;
            let deletion = previous.get(column + 1).copied().unwrap_or(usize::MAX) + 1;
            let substitution = previous.get(column).copied().unwrap_or(usize::MAX)
                + usize::from(left_char != right_char);
            current.push(insertion.min(deletion).min(substitution));
        }
        previous = current;
    }
    previous.last().copied().unwrap_or(0)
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
    use crate::assertion::AssertionKind;
    use crate::rules::tests::{case, output};

    fn evaluate(kind: AssertionKind, text: &str) -> crate::score::Score {
        let case = case();
        let output = output(text);
        let ctx = RuleContext {
            output: &output,
            case: &case,
        };
        let assertion = crate::assertion::Assertion {
            kind,
            metric: None,
            threshold: None,
            negate: false,
            weight: None,
        };
        crate::rules::evaluate_rule(&assertion, &ctx).unwrap()
    }

    #[test]
    fn contains_is_case_sensitive() {
        assert!(
            evaluate(
                AssertionKind::Contains {
                    value: "refund".into()
                },
                "A refund"
            )
            .is_passed
        );
        assert!(
            !evaluate(
                AssertionKind::Contains {
                    value: "refund".into()
                },
                "A REFUND"
            )
            .is_passed
        );
    }

    #[test]
    fn icontains_ignores_case() {
        assert!(
            evaluate(
                AssertionKind::Icontains {
                    value: "REFUND".into()
                },
                "a refund"
            )
            .is_passed
        );
        assert!(
            !evaluate(
                AssertionKind::Icontains {
                    value: "refund".into()
                },
                "a return"
            )
            .is_passed
        );
    }

    #[test]
    fn contains_any_needs_one_value() {
        let kind = AssertionKind::ContainsAny {
            values: vec!["refund".into(), "return".into()],
            case_sensitive: false,
        };
        assert!(evaluate(kind.clone(), "I want a RETURN").is_passed);
        assert!(!evaluate(kind, "I want a replacement").is_passed);
    }

    #[test]
    fn contains_any_case_sensitive_flag_is_honoured() {
        let kind = AssertionKind::ContainsAny {
            values: vec!["REFUND".into()],
            case_sensitive: true,
        };
        assert!(!evaluate(kind.clone(), "refund").is_passed);
        assert!(evaluate(kind, "REFUND").is_passed);
    }

    #[test]
    fn contains_all_scores_the_share() {
        let kind = |values: Vec<String>| AssertionKind::ContainsAll {
            values,
            case_sensitive: false,
        };
        assert!(
            evaluate(
                kind(vec!["refund".into(), "policy".into()]),
                "The refund policy"
            )
            .is_passed
        );
        let half = evaluate(kind(vec!["refund".into(), "policy".into()]), "The refund");
        assert_eq!(half.value, 0.5);
        assert!(!half.is_passed);
        assert_eq!(
            half.reason.as_deref(),
            Some("Output contains 1 of 2 required values.")
        );
        // An empty list has nothing missing.
        assert!(evaluate(kind(Vec::new()), "anything").is_passed);
    }

    #[test]
    fn equals_trims_both_sides() {
        assert!(
            evaluate(
                AssertionKind::Equals {
                    value: " yes ".into()
                },
                "yes\n"
            )
            .is_passed
        );
        assert!(
            !evaluate(
                AssertionKind::Equals {
                    value: "yes".into()
                },
                "yes please"
            )
            .is_passed
        );
    }

    #[test]
    fn starts_with_ignores_leading_whitespace() {
        assert!(
            evaluate(
                AssertionKind::StartsWith { value: "Hi".into() },
                "  Hi there"
            )
            .is_passed
        );
        assert!(!evaluate(AssertionKind::StartsWith { value: "Hi".into() }, "Bye Hi").is_passed);
    }

    #[test]
    fn regex_matches_anywhere() {
        assert!(
            evaluate(
                AssertionKind::Regex {
                    value: r"\d{3}-\d{4}".into()
                },
                "call 555-1234"
            )
            .is_passed
        );
        assert!(
            !evaluate(
                AssertionKind::Regex {
                    value: r"\d{3}-\d{4}".into()
                },
                "no number"
            )
            .is_passed
        );
    }

    #[test]
    fn invalid_regex_scores_zero_and_fails_despite_negate() {
        let case = case();
        let output = output("anything");
        let ctx = RuleContext {
            output: &output,
            case: &case,
        };
        let assertion = crate::assertion::Assertion {
            kind: AssertionKind::Regex { value: "(".into() },
            metric: None,
            threshold: None,
            negate: true,
            weight: None,
        };
        let score = crate::rules::evaluate_rule(&assertion, &ctx).unwrap();
        assert_eq!(score.value, 0.0);
        assert!(!score.is_passed);
        assert_eq!(
            score.reason.as_deref(),
            Some("Invalid regular expression in assertion.")
        );
    }

    #[test]
    fn similar_uses_normalised_distance() {
        let exact = evaluate(
            AssertionKind::Similar {
                value: "kitten".into(),
            },
            "kitten",
        );
        assert_eq!(exact.value, 1.0);
        // one substitution over six chars.
        let close = evaluate(
            AssertionKind::Similar {
                value: "kitten".into(),
            },
            "sitten",
        );
        assert!((close.value - 5.0 / 6.0).abs() < 1e-9);
        assert!(close.is_passed, "0.83 is above the default 0.8");
        let far = evaluate(
            AssertionKind::Similar {
                value: "kitten".into(),
            },
            "dog",
        );
        assert!(far.value < 0.5);
        assert!(!far.is_passed);
        // Both empty is a perfect match.
        assert_eq!(
            evaluate(
                AssertionKind::Similar {
                    value: String::new()
                },
                ""
            )
            .value,
            1.0
        );
    }

    #[test]
    fn length_checks_bounds() {
        assert!(
            evaluate(
                AssertionKind::Length {
                    min: Some(2),
                    max: Some(4)
                },
                "abc"
            )
            .is_passed
        );
        let too_long = evaluate(
            AssertionKind::Length {
                min: Some(1),
                max: Some(3),
            },
            "abcd",
        );
        assert!(!too_long.is_passed);
        assert_eq!(
            too_long.reason.as_deref(),
            Some("Output length 4 is outside 1-3 characters.")
        );
        let too_short = evaluate(
            AssertionKind::Length {
                min: Some(5),
                max: None,
            },
            "abc",
        );
        assert!(!too_short.is_passed);
        // No bounds means anything passes.
        assert!(
            evaluate(
                AssertionKind::Length {
                    min: None,
                    max: None
                },
                ""
            )
            .is_passed
        );
    }

    #[test]
    fn levenshtein_is_symmetric() {
        let a: Vec<char> = "flaw".chars().collect();
        let b: Vec<char> = "lawn".chars().collect();
        assert_eq!(levenshtein(&a, &b), levenshtein(&b, &a));
        assert_eq!(levenshtein(&a, &b), 2);
        assert_eq!(levenshtein(&[], &a), 4);
    }
}

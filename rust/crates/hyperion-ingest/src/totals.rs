//! Trace token and cost totals from the spans that are actually stored.

use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use crate::model::SpanRow;

/// The token and cost totals of one trace.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Totals {
    pub tokens_input: i64,
    pub tokens_output: i64,
    /// Sum of the priced spans; `None` when no usage span could be priced.
    pub cost_micro_usd: Option<i64>,
    /// True when a usage span carried tokens but no price, so the sum is a lower bound.
    pub is_cost_partial: bool,
}

/// Totals for one trace's stored spans.
///
/// A span carries usage when any of `tokensInput`, `tokensOutput` or `costMicroUsd` is positive.
/// Only the **leaf-most** usage spans are summed: a usage span with a usage descendant in the
/// same slice is skipped, so a parent that mirrors its children is not counted twice. A parent
/// that is not in `spans` (because it has not arrived yet) does not hide its children.
///
/// Call this after every upsert, on all stored spans of the trace, rather than adding deltas
/// together: a child may arrive before its parent, and a retried request may arrive twice.
#[must_use]
pub fn trace_totals(spans: &[SpanRow]) -> Totals {
    let rows: Vec<&SpanRow> = spans.iter().collect();
    totals_for(&rows)
}

pub(crate) fn totals_for(spans: &[&SpanRow]) -> Totals {
    let by_id: BTreeMap<(&str, &str), &SpanRow> = spans
        .iter()
        .copied()
        .map(|row| ((row.trace_id.as_str(), row.span_id.as_str()), row))
        .collect();

    // Every ancestor of a usage span is not a leaf, even when the relationship is several levels
    // deep. The visited set stops a malicious parent cycle from looping forever.
    let mut has_usage_descendant: BTreeSet<(&str, &str)> = BTreeSet::new();
    for span in spans.iter().copied().filter(|row| carries_usage(row)) {
        let mut seen: BTreeSet<&str> = BTreeSet::new();
        let mut parent = span.parent_span_id.as_deref();
        while let Some(parent_id) = parent {
            if !seen.insert(parent_id) {
                break;
            }
            let Some(parent_row) = by_id.get(&(span.trace_id.as_str(), parent_id)) else {
                break;
            };
            if carries_usage(parent_row) {
                has_usage_descendant
                    .insert((parent_row.trace_id.as_str(), parent_row.span_id.as_str()));
            }
            parent = parent_row.parent_span_id.as_deref();
        }
    }

    let mut totals = Totals::default();
    let mut known = 0_i64;
    let mut any_known = false;
    for span in spans.iter().copied() {
        if !carries_usage(span)
            || has_usage_descendant.contains(&(span.trace_id.as_str(), span.span_id.as_str()))
        {
            continue;
        }
        totals.tokens_input = totals.tokens_input.saturating_add(span.tokens_input.max(0));
        totals.tokens_output = totals
            .tokens_output
            .saturating_add(span.tokens_output.max(0));
        match span.cost_micro_usd {
            Some(cost) => {
                known = known.saturating_add(cost.max(0));
                any_known = true;
            }
            None => totals.is_cost_partial = true,
        }
    }
    totals.cost_micro_usd = any_known.then_some(known);
    totals
}

/// The model of the trace: the span that carried the most tokens, since a request span may name
/// the agent while its child chat span names the model. Ties go to the earliest start, then the
/// smallest span id, so the choice is stable.
#[must_use]
pub fn trace_model(spans: &[SpanRow]) -> Option<String> {
    spans
        .iter()
        .filter(|span| span.model.is_some())
        .min_by(|left, right| {
            let left_tokens = left.tokens_input.saturating_add(left.tokens_output);
            let right_tokens = right.tokens_input.saturating_add(right.tokens_output);
            right_tokens
                .cmp(&left_tokens)
                .then_with(|| left.started_at.cmp(&right.started_at))
                .then_with(|| left.span_id.cmp(&right.span_id))
        })
        .and_then(|span| span.model.clone())
}

fn carries_usage(row: &SpanRow) -> bool {
    row.tokens_input > 0 || row.tokens_output > 0 || row.cost_micro_usd.is_some_and(|cost| cost > 0)
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]

    use chrono::{DateTime, Utc};
    use serde_json::json;

    use super::*;
    use crate::model::{SpanKind, SpanStatus};

    fn row(id: &str, parent: Option<&str>, tokens_in: i64, tokens_out: i64, cost: i64) -> SpanRow {
        SpanRow {
            trace_id: "01".repeat(16),
            span_id: id.to_owned(),
            parent_span_id: parent.map(str::to_owned),
            name: id.to_owned(),
            kind: SpanKind::Internal,
            operation: None,
            model: None,
            provider: None,
            prompt_key: None,
            prompt_version: None,
            status: SpanStatus::Unset,
            status_message: None,
            input: None,
            output: None,
            tokens_input: tokens_in,
            tokens_output: tokens_out,
            cost_micro_usd: Some(cost),
            attributes: json!({}),
            events: json!([]),
            started_at: DateTime::<Utc>::UNIX_EPOCH,
            ended_at: None,
            duration_ms: None,
        }
    }

    #[test]
    fn a_parent_that_mirrors_its_child_is_counted_once() {
        let spans = vec![
            row("aa", None, 100, 100, 7),
            row("bb", Some("aa"), 50, 60, 3),
        ];
        assert_eq!(
            trace_totals(&spans),
            Totals {
                tokens_input: 50,
                tokens_output: 60,
                cost_micro_usd: Some(3),
                is_cost_partial: false,
            }
        );
    }

    #[test]
    fn a_child_only_slice_counts_the_child() {
        let spans = vec![row("bb", Some("aa"), 5, 6, 1)];
        assert_eq!(
            trace_totals(&spans),
            Totals {
                tokens_input: 5,
                tokens_output: 6,
                cost_micro_usd: Some(1),
                is_cost_partial: false,
            }
        );
    }

    #[test]
    fn a_usage_grandchild_hides_the_grandparent() {
        let spans = vec![
            row("aa", None, 10, 10, 0),
            row("bb", Some("aa"), 0, 0, 0),
            row("cc", Some("bb"), 1, 2, 4),
        ];
        assert_eq!(
            trace_totals(&spans),
            Totals {
                tokens_input: 1,
                tokens_output: 2,
                cost_micro_usd: Some(4),
                is_cost_partial: false,
            }
        );
    }

    #[test]
    fn a_parent_cycle_does_not_hang() {
        let spans = vec![
            row("aa", Some("bb"), 1, 0, 0),
            row("bb", Some("aa"), 2, 0, 0),
        ];
        let totals = trace_totals(&spans);
        assert_eq!(totals.tokens_input, 0, "each span has a usage ancestor");
    }

    #[test]
    fn spans_without_usage_do_not_hide_a_usage_ancestor() {
        let spans = [
            row("aa", None, 9, 9, 9),
            row("bb", Some("aa"), 0, 0, 0),
            row("cc", Some("bb"), 0, 0, 0),
        ];
        assert_eq!(trace_totals(&spans).tokens_input, 9);
    }
}

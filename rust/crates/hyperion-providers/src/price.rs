//! Model price table and cost computation.
use hyperion_core::{MicroUsd, TokenUsage};
use serde::{Deserialize, Serialize};

/// One price row: input and output cost in micro-USD per million tokens for
/// models whose name starts with `model_prefix`.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ModelPrice {
    pub provider: String,
    pub model_prefix: String,
    pub input_micro_usd_per_mtok: i64,
    pub output_micro_usd_per_mtok: i64,
}

/// Lookup of model prices by longest matching `model_prefix`.
#[derive(Debug, Clone, Default)]
pub struct PriceTable(Vec<ModelPrice>);

impl PriceTable {
    #[must_use]
    pub fn new(rows: Vec<ModelPrice>) -> Self {
        Self(rows)
    }

    /// The built-in rows, matching the seed in `migrations/0001_init.sql`.
    #[must_use]
    pub fn builtin() -> Self {
        let rows = vec![
            ("openai", "gpt-4o-mini", 150_000, 600_000),
            ("openai", "gpt-4o", 2_500_000, 10_000_000),
            ("openai", "gpt-4.1-mini", 400_000, 1_600_000),
            ("openai", "gpt-4.1", 2_000_000, 8_000_000),
            ("anthropic", "claude-3-5-haiku", 800_000, 4_000_000),
            ("anthropic", "claude-sonnet-4", 3_000_000, 15_000_000),
            ("anthropic", "claude-opus-4", 15_000_000, 75_000_000),
            ("google", "gemini-2.5-flash", 300_000, 2_500_000),
            ("google", "gemini-2.5-pro", 1_250_000, 10_000_000),
            ("deepseek", "deepseek-chat", 270_000, 1_100_000),
        ];
        Self(
            rows.into_iter()
                .map(
                    |(
                        provider,
                        model_prefix,
                        input_micro_usd_per_mtok,
                        output_micro_usd_per_mtok,
                    )| ModelPrice {
                        provider: provider.to_string(),
                        model_prefix: model_prefix.to_string(),
                        input_micro_usd_per_mtok,
                        output_micro_usd_per_mtok,
                    },
                )
                .collect(),
        )
    }

    /// Cost for one completion: `ceil((in*pi + out*po) / 1_000_000)` using
    /// the longest `model_prefix` that prefixes `model`, across providers.
    /// Returns 0 when no row matches.
    #[must_use]
    pub fn cost(&self, model: &str, tokens: TokenUsage) -> MicroUsd {
        let row = self
            .0
            .iter()
            .filter(|r| model.starts_with(&r.model_prefix))
            .max_by_key(|r| r.model_prefix.len());
        row.map_or(MicroUsd(0), |r| {
            let total = u128::from(tokens.input)
                * u128::try_from(r.input_micro_usd_per_mtok).unwrap_or_default()
                + u128::from(tokens.output)
                    * u128::try_from(r.output_micro_usd_per_mtok).unwrap_or_default();
            let micro = total.div_ceil(1_000_000);
            MicroUsd(i64::try_from(micro).unwrap_or(i64::MAX))
        })
    }
}

#[cfg(test)]
mod tests {
    #![allow(
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::indexing_slicing,
        reason = "tests"
    )]
    use super::PriceTable;
    use hyperion_core::{MicroUsd, TokenUsage};

    fn tokens(input: u64, output: u64) -> TokenUsage {
        TokenUsage { input, output }
    }

    #[test]
    fn builtin_gpt4o_mini_cost() {
        let table = PriceTable::builtin();
        // 1000 in * 150000 + 1000 out * 600000 = 750000000 / 1e6 = 750.
        assert_eq!(table.cost("gpt-4o-mini", tokens(1000, 1000)), MicroUsd(750));
    }

    #[test]
    fn longest_prefix_wins() {
        let table = PriceTable::builtin();
        // "gpt-4o-mini" (9 chars) beats "gpt-4o" (6 chars) for "gpt-4o-mini-x".
        let mini = table.cost("gpt-4o-mini-x", tokens(1_000_000, 0));
        let plain = table.cost("gpt-4o-x", tokens(1_000_000, 0));
        assert_eq!(mini, MicroUsd(150_000));
        assert_eq!(plain, MicroUsd(2_500_000));
    }

    #[test]
    fn rounds_up() {
        let table = PriceTable::builtin();
        assert_eq!(table.cost("gpt-4o-mini", tokens(1, 0)), MicroUsd(1));
    }

    #[test]
    fn unknown_model_is_zero() {
        let table = PriceTable::builtin();
        assert_eq!(table.cost("unknown-model", tokens(100, 100)), MicroUsd(0));
        assert_eq!(table.cost("gpt-4o-mini", tokens(0, 0)), MicroUsd(0));
    }

    #[test]
    fn anthropic_row() {
        let table = PriceTable::builtin();
        // 500 in * 800000 + 500 out * 4000000 = 2.4e9 / 1e6 = 2400.
        assert_eq!(
            table.cost("claude-3-5-haiku-20241022", tokens(500, 500)),
            MicroUsd(2400)
        );
    }
}

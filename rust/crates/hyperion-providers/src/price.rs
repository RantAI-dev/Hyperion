//! Model price table and cost computation.
use hyperion_core::{MicroUsd, TokenUsage};
use serde::{Deserialize, Serialize};

use crate::error::ProviderError;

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

    /// Rejects rows with negative prices (a bad seed must fail loudly
    /// instead of costing 0). Callers loading rows from the database check
    /// them before use.
    pub fn validate(&self) -> Result<(), ProviderError> {
        for row in &self.0 {
            if row.input_micro_usd_per_mtok < 0 || row.output_micro_usd_per_mtok < 0 {
                return Err(ProviderError::Config(format!(
                    "negative price for {} {}",
                    row.provider, row.model_prefix
                )));
            }
        }
        Ok(())
    }

    /// Cost for one completion: `ceil((in*pi + out*po) / 1_000_000)` using
    /// the longest `model_prefix` that prefixes `model`, across providers.
    /// `None` when no row matches: an unpriced model's cost is unknown, not zero.
    #[must_use]
    pub fn cost(&self, model: &str, tokens: TokenUsage) -> Option<MicroUsd> {
        let row = self
            .0
            .iter()
            .filter(|r| model.starts_with(&r.model_prefix))
            .max_by_key(|r| r.model_prefix.len());
        row.map(|r| {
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
    use super::{ModelPrice, PriceTable};
    use hyperion_core::{MicroUsd, TokenUsage};

    fn tokens(input: u64, output: u64) -> TokenUsage {
        TokenUsage { input, output }
    }

    #[test]
    fn builtin_gpt4o_mini_cost() {
        let table = PriceTable::builtin();
        // 1000 in * 150000 + 1000 out * 600000 = 750000000 / 1e6 = 750.
        assert_eq!(
            table.cost("gpt-4o-mini", tokens(1000, 1000)),
            Some(MicroUsd(750))
        );
    }

    #[test]
    fn longest_prefix_wins() {
        let table = PriceTable::builtin();
        // "gpt-4o-mini" (9 chars) beats "gpt-4o" (6 chars) for "gpt-4o-mini-x".
        let mini = table.cost("gpt-4o-mini-x", tokens(1_000_000, 0));
        let plain = table.cost("gpt-4o-x", tokens(1_000_000, 0));
        assert_eq!(mini, Some(MicroUsd(150_000)));
        assert_eq!(plain, Some(MicroUsd(2_500_000)));
    }

    #[test]
    fn rounds_up() {
        let table = PriceTable::builtin();
        assert_eq!(table.cost("gpt-4o-mini", tokens(1, 0)), Some(MicroUsd(1)));
    }

    #[test]
    fn an_unpriced_model_has_no_cost() {
        let table = PriceTable::builtin();
        assert_eq!(table.cost("unknown-model", tokens(100, 100)), None);
        assert_eq!(table.cost("gpt-4o-mini", tokens(0, 0)), Some(MicroUsd(0)));
    }

    #[test]
    fn builtin_matches_migration_seed() {
        // Simple string scan of the INSERT in migrations/0001_init.sql.
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../../migrations/0001_init.sql");
        let sql = std::fs::read_to_string(&path).unwrap();
        let mut seed = Vec::new();
        for line in sql.lines() {
            let line = line.trim();
            if !line.starts_with("('01936f00-") {
                continue;
            }
            let fields: Vec<&str> = line
                .trim_matches(|c| c == ',' || c == ';')
                .trim_start_matches('(')
                .trim_end_matches(')')
                .split(',')
                .map(str::trim)
                .collect();
            // fields: id, provider, prefix, input, output
            let provider = fields[1].trim_matches('\'');
            let prefix = fields[2].trim_matches('\'');
            let input = fields[3].parse::<i64>().unwrap();
            let output = fields[4].parse::<i64>().unwrap();
            seed.push((provider.to_string(), prefix.to_string(), input, output));
        }
        assert_eq!(seed.len(), 10);
        let table = PriceTable::builtin();
        table.validate().unwrap();
        for (provider, prefix, input, output) in &seed {
            assert!(
                table.0.iter().any(|r| &r.provider == provider
                    && &r.model_prefix == prefix
                    && r.input_micro_usd_per_mtok == *input
                    && r.output_micro_usd_per_mtok == *output),
                "missing price row {provider} {prefix}"
            );
        }
        assert_eq!(table.0.len(), seed.len());
    }

    #[test]
    fn negative_price_is_rejected() {
        let table = PriceTable::new(vec![ModelPrice {
            provider: "x".to_string(),
            model_prefix: "m".to_string(),
            input_micro_usd_per_mtok: -1,
            output_micro_usd_per_mtok: 0,
        }]);
        assert!(table.validate().is_err());
    }

    #[test]
    fn anthropic_row() {
        let table = PriceTable::builtin();
        // 500 in * 800000 + 500 out * 4000000 = 2.4e9 / 1e6 = 2400.
        assert_eq!(
            table.cost("claude-3-5-haiku-20241022", tokens(500, 500)),
            Some(MicroUsd(2400))
        );
    }
}

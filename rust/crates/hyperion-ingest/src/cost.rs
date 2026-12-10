//! What a model call costs, asked of whoever owns the price table.

/// Looks up the price of one model call. `hyperion-ingest` holds no prices: the API builds an
/// implementor from the `models` table and passes it in, which keeps this crate pure.
pub trait CostFn {
    /// Millionths of a US dollar for this call, or `None` when the model is not priced. Providers
    /// price in USD and a single call costs a fraction of a cent, so the unit is an integer.
    fn cost_micro_usd(
        &self,
        provider: Option<&str>,
        model: &str,
        tokens_in: i64,
        tokens_out: i64,
    ) -> Option<i64>;
}

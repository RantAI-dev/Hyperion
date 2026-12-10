//! The model price table as an instance admin last stored it. Every cost the API computes reads it
//! here, never the compiled-in seed: an admin who prices a model, or removes every row, is obeyed.
use hyperion_db::repo::model_prices;
use hyperion_providers::{ModelPrice, PriceTable};
use sqlx::PgConnection;

use crate::error::ApiResult;

/// The stored table; an empty one prices nothing.
///
/// # Errors
/// A database error.
pub async fn table(conn: &mut PgConnection) -> ApiResult<PriceTable> {
    let rows = model_prices::list(conn).await?;
    Ok(PriceTable::new(
        rows.into_iter()
            .map(|row| ModelPrice {
                provider: row.provider,
                model_prefix: row.model_prefix,
                input_micro_usd_per_mtok: row.input_micro_usd_per_mtok,
                output_micro_usd_per_mtok: row.output_micro_usd_per_mtok,
            })
            .collect(),
    ))
}

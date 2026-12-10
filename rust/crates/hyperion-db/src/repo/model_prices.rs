//! The model price table, as the owner seeded it. The API turns these rows into the price lookup
//! `hyperion-ingest` asks for; the database crate holds no provider types.
use sqlx::PgConnection;

use crate::error::DbError;

/// One seeded price row: micro-USD per million tokens for models whose name starts with the prefix.
#[derive(Debug, Clone, sqlx::FromRow)]
pub struct PriceRow {
    pub provider: String,
    pub model_prefix: String,
    pub input_micro_usd_per_mtok: i64,
    pub output_micro_usd_per_mtok: i64,
}

/// Every price row, longest prefix first so a caller may stop at the first match.
///
/// # Errors
/// A driver error.
pub async fn list(conn: &mut PgConnection) -> Result<Vec<PriceRow>, DbError> {
    let rows = sqlx::query_as::<_, PriceRow>(
        "select provider, model_prefix, input_micro_usd_per_mtok, output_micro_usd_per_mtok
         from model_prices order by length(model_prefix) desc",
    )
    .fetch_all(&mut *conn)
    .await?;
    Ok(rows)
}

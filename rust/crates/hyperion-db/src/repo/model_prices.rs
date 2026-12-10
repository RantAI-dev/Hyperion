//! The model price table, as the owner seeded it. The API turns these rows into the price lookup
//! `hyperion-ingest` asks for; the database crate holds no provider types.
use sqlx::PgConnection;
use uuid::Uuid;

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

/// One row an instance admin wants stored; negative prices are refused before they reach here.
pub struct NewPrice {
    pub provider: String,
    pub model_prefix: String,
    pub input_micro_usd_per_mtok: i64,
    pub output_micro_usd_per_mtok: i64,
}

/// Replaces the whole table, so the request is the source of truth and a repeat is a no-op.
///
/// # Errors
/// A driver error.
pub async fn replace_all(
    conn: &mut PgConnection,
    rows: &[NewPrice],
) -> Result<Vec<PriceRow>, DbError> {
    sqlx::query("delete from model_prices")
        .execute(&mut *conn)
        .await?;
    for row in rows {
        sqlx::query(
            "insert into model_prices
               (id, provider, model_prefix, input_micro_usd_per_mtok,
                output_micro_usd_per_mtok)
             values ($1, $2, $3, $4, $5)",
        )
        .bind(Uuid::now_v7())
        .bind(&row.provider)
        .bind(&row.model_prefix)
        .bind(row.input_micro_usd_per_mtok)
        .bind(row.output_micro_usd_per_mtok)
        .execute(&mut *conn)
        .await?;
    }
    list(&mut *conn).await
}

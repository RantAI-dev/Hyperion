//! The transaction type every repository call runs inside, and the two ways to open one.
use uuid::Uuid;

use crate::error::DbError;

/// A transaction borrowed from the app pool, which runs as `hyperion_app` and is therefore subject
/// to row-level security.
pub type Tx = sqlx::Transaction<'static, sqlx::Postgres>;

/// Opens a transaction and sets the tenant it may see.
///
/// `set_config(..., true)` keeps the setting for this transaction only; the connection returns to
/// the pool without it.
pub(crate) async fn begin_tenant(pool: &sqlx::PgPool, org_id: Uuid) -> Result<Tx, DbError> {
    let mut tx = pool.begin().await?;
    sqlx::query("select set_config('hyperion.org_id', $1, true)")
        .bind(org_id.to_string())
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

/// Opens a transaction with no tenant: policies match nothing, except platform rows (`org_id NULL`)
/// and the `security definer` lookup functions.
pub(crate) async fn begin_system(pool: &sqlx::PgPool) -> Result<Tx, DbError> {
    Ok(pool.begin().await?)
}

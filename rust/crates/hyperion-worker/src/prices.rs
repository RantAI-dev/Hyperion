//! The model price table as an instance admin last stored it. Costs on eval trials, judge calls and
//! online scores come from here, never from the compiled-in seed, so `PUT /v1/admin/model-prices`
//! reaches every cost the worker writes. A short cache keeps a busy worker off the table per job.
use std::sync::Arc;
use std::time::{Duration, Instant};

use hyperion_db::Db;
use hyperion_db::repo::model_prices;
use hyperion_providers::{ModelPrice, PriceTable};
use tokio::sync::Mutex;

use crate::error::JobError;

/// How long a read stays current: an admin's change shows within this, without a restart.
const FRESH_FOR: Duration = Duration::from_secs(30);

#[derive(Default)]
pub struct Prices {
    cached: Mutex<Option<(Instant, Arc<PriceTable>)>>,
}

impl Prices {
    /// The stored table, read again once the cached copy is older than [`FRESH_FOR`].
    ///
    /// # Errors
    /// A database error, which the job loop retries.
    pub async fn current(&self, db: &Db) -> Result<Arc<PriceTable>, JobError> {
        let mut cached = self.cached.lock().await;
        if let Some((read_at, table)) = cached.as_ref()
            && read_at.elapsed() < FRESH_FOR
        {
            return Ok(Arc::clone(table));
        }
        let mut tx = db.system().await?;
        let rows = model_prices::list(&mut tx).await?;
        tx.commit().await?;
        let table = Arc::new(PriceTable::new(
            rows.into_iter()
                .map(|row| ModelPrice {
                    provider: row.provider,
                    model_prefix: row.model_prefix,
                    input_micro_usd_per_mtok: row.input_micro_usd_per_mtok,
                    output_micro_usd_per_mtok: row.output_micro_usd_per_mtok,
                })
                .collect(),
        ));
        *cached = Some((Instant::now(), Arc::clone(&table)));
        Ok(table)
    }
}

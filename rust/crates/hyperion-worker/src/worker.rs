//! A worker process: its database pools, config, HTTP client and price table, and the dispatch
//! from a claimed job to its handler.
use std::sync::Arc;

use hyperion_db::Db;
use hyperion_db::models::ops::ClaimedJob;
use hyperion_providers::{AlertClient, PriceTable, build_client};

use crate::prices::Prices;

use crate::config::WorkerConfig;
use crate::error::{JobError, WorkerError};
use crate::handlers;
use hyperion_db::crypto::Cipher;

/// Everything a handler may use.
#[derive(Clone)]
pub struct Worker {
    pub db: Db,
    pub config: Arc<WorkerConfig>,
    pub client: reqwest::Client,
    /// Slack and PagerDuty delivery, with the same egress rules as every other outbound call.
    pub alerts: AlertClient,
    prices: Arc<Prices>,
}

impl Worker {
    /// Connects the pools and builds the HTTP client.
    ///
    /// # Errors
    /// A connection failure or a client the egress policy refuses.
    pub async fn connect(config: WorkerConfig) -> Result<Self, WorkerError> {
        let db = Db::connect(&config.database_url, 8).await?;
        Self::new(db, config)
    }

    /// Builds a worker around an existing database handle, which the tests and the CLI use.
    ///
    /// # Errors
    /// A client the egress policy refuses.
    pub fn new(db: Db, config: WorkerConfig) -> Result<Self, WorkerError> {
        let client = build_client(&config.egress).map_err(|_| WorkerError::Client)?;
        let alerts = AlertClient::new(&config.egress).map_err(|_| WorkerError::Client)?;
        Ok(Self {
            db,
            config: Arc::new(config),
            client,
            alerts,
            prices: Arc::new(Prices::default()),
        })
    }

    /// The model price table an instance admin last stored.
    ///
    /// # Errors
    /// A database error.
    pub async fn prices(&self) -> Result<Arc<PriceTable>, JobError> {
        self.prices.current(&self.db).await
    }

    /// The cipher for stored secrets.
    ///
    /// # Errors
    /// `JobError::broken` when the configured key is not 32 bytes.
    pub fn cipher(&self) -> Result<Cipher, JobError> {
        Cipher::new(&self.config.encryption_key)
            .map_err(|_| JobError::broken("the worker has no usable encryption key"))
    }

    /// Runs one claimed job to completion.
    ///
    /// # Errors
    /// Whatever the handler refused; the loop turns it into a retry or a failed row.
    pub async fn handle(&self, job: &ClaimedJob) -> Result<(), JobError> {
        handlers::handle(self, job).await
    }
}

//! A worker process: its database pools, config, HTTP client and price table, and the dispatch
//! from a claimed job to its handler.
use std::sync::Arc;

use hyperion_db::Db;
use hyperion_db::models::ops::ClaimedJob;
use hyperion_providers::{PriceTable, build_client};

use crate::config::WorkerConfig;
use crate::crypto::Cipher;
use crate::error::{JobError, WorkerError};
use crate::handlers;

/// Everything a handler may use.
#[derive(Clone)]
pub struct Worker {
    pub db: Db,
    pub config: Arc<WorkerConfig>,
    pub client: reqwest::Client,
    pub prices: Arc<PriceTable>,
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
        Ok(Self {
            db,
            config: Arc::new(config),
            client,
            prices: Arc::new(PriceTable::builtin()),
        })
    }

    /// The cipher for stored secrets.
    ///
    /// # Errors
    /// `JobError::broken` when the worker has no key and the handler needs one.
    pub fn cipher(&self) -> Result<Cipher, JobError> {
        Cipher::from_config(self.config.encryption_key.as_deref())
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

//! The API, and optionally the worker beside it, in one process with one shutdown signal.
//!
//! `hyperion serve --with-worker` and the end-to-end test both call [`run`], so what the test
//! proves is what the command does: migrate once, serve the router, and let a failure in either
//! half stop the other gracefully.

use std::future::Future;

use hyperion_api::{ApiConfig, ApiStartError};
use hyperion_db::Db;
use hyperion_worker::{Worker, WorkerConfig, WorkerError};
use tokio::net::TcpListener;
use tokio::sync::watch;
use tokio::task::JoinSet;

/// Why the process could not start, or had to stop non-zero.
#[derive(Debug, thiserror::Error)]
pub enum ServeError {
    #[error("configuration: {0}")]
    ApiConfig(#[from] hyperion_api::ConfigError),
    #[error("configuration: {0}")]
    WorkerConfig(#[from] hyperion_worker::ConfigError),
    #[error("database: {0}")]
    Database(#[from] hyperion_db::DbError),
    #[error("server: {0}")]
    Api(#[from] ApiStartError),
    #[error("worker: {0}")]
    Worker(#[from] WorkerError),
    #[error("a background task stopped unexpectedly: {0}")]
    Task(#[from] tokio::task::JoinError),
}

impl ServeError {
    /// `2` for a configuration problem, `3` for anything that failed at runtime.
    #[must_use]
    pub const fn exit_code(&self) -> u8 {
        match self {
            Self::ApiConfig(_) | Self::WorkerConfig(_) => crate::exit::USAGE,
            Self::Api(ApiStartError::Config(_)) => crate::exit::USAGE,
            Self::Database(_) | Self::Api(_) | Self::Worker(_) | Self::Task(_) => {
                crate::exit::RUN_ERROR
            }
        }
    }
}

/// The error and every cause below it on one line. A person at a terminal and the log line both
/// need the driver's text, which the API's error bodies deliberately leave out.
#[must_use]
pub fn describe(error: &ServeError) -> String {
    let mut text = error.to_string();
    let mut source = std::error::Error::source(error);
    while let Some(cause) = source {
        text.push_str(": ");
        text.push_str(&cause.to_string());
        source = cause.source();
    }
    text
}

/// Migrates `db` and runs the API on `listener`, with `worker` in the same process when given.
///
/// Both halves share one shutdown: the `shutdown` future is the only thing that stops a healthy
/// process, and whichever half ends first stops the other with the same signal.
///
/// # Errors
/// [`ServeError`] naming the half that failed.
pub async fn run(
    db: Db,
    api: ApiConfig,
    worker: Option<WorkerConfig>,
    listener: TcpListener,
    shutdown: impl Future<Output = ()> + Send + 'static,
) -> Result<(), ServeError> {
    db.migrate().await?;
    // Build the worker before anything starts listening: a client the egress policy refuses is a
    // startup failure, not a half-started process.
    let worker = worker
        .map(|config| Worker::new(db.clone(), config))
        .transpose()?;

    let (stop, stopped) = watch::channel(false);
    let trigger = tokio::spawn({
        let stop = stop.clone();
        async move {
            shutdown.await;
            let _ = stop.send(true);
        }
    });

    let mut halves: JoinSet<Result<(), ServeError>> = JoinSet::new();
    halves.spawn({
        let stopped = stopped.clone();
        async move {
            hyperion_api::serve_until(db, api, listener, wait_for_stop(stopped)).await?;
            Ok(())
        }
    });
    if let Some(worker) = worker {
        halves.spawn(async move {
            hyperion_worker::run_until(worker, wait_for_stop(stopped)).await;
            Ok(())
        });
    }

    let mut failure: Option<ServeError> = None;
    while let Some(outcome) = halves.join_next().await {
        // One half ended: a healthy one drains on this signal, a failed one has already told the
        // others to do the same.
        let _ = stop.send(true);
        match outcome {
            Ok(Ok(())) => {}
            Ok(Err(error)) => {
                tracing::error!(error = %describe(&error), "the instance stopped because a part failed");
                failure.get_or_insert(error);
            }
            Err(error) => {
                tracing::error!(error = %error, "a background task stopped unexpectedly");
                failure.get_or_insert(ServeError::Task(error));
            }
        }
    }
    trigger.abort();
    match failure {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Resolves once the shared shutdown signal is sent.
async fn wait_for_stop(mut stop: watch::Receiver<bool>) {
    if *stop.borrow() {
        return;
    }
    let _ = stop.changed().await;
}

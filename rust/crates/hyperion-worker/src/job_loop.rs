//! The job loop: claim with `FOR UPDATE SKIP LOCKED`, run up to `concurrency` handlers, heartbeat
//! their leases, turn a failure into a backoff or a failed row, and drain on shutdown.
use std::collections::HashMap;
use std::future::Future;
use std::time::Duration;

use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::repo::jobs;
use tokio::task::JoinSet;
use uuid::Uuid;

use crate::config::WorkerConfig;
use crate::error::{JobError, WorkerError};
use crate::schedule;
use crate::worker::Worker;

/// Runs until SIGINT or SIGTERM, then drains.
///
/// # Errors
/// A database the worker cannot reach, or a client it cannot build.
pub async fn run(config: WorkerConfig) -> Result<(), WorkerError> {
    let worker = Worker::connect(config).await?;
    run_until(worker, shutdown_signal()).await;
    Ok(())
}

/// Runs the loop until `shutdown` resolves. On shutdown it stops claiming, waits up to the
/// configured stop timeout for running handlers, then aborts them and returns their jobs to
/// `queued` explicitly rather than waiting for the stale requeue.
pub async fn run_until(worker: Worker, shutdown: impl Future<Output = ()> + Send + 'static) {
    let (sender, receiver) = tokio::sync::watch::channel(false);
    let ticker = {
        let db = worker.db.clone();
        let config = (*worker.config).clone();
        let mut receiver = receiver.clone();
        tokio::spawn(async move {
            let stopped = async move {
                let _ = receiver.changed().await;
            };
            schedule::run_ticker(db, config, stopped).await;
        })
    };
    let shutdown_task = {
        let sender = sender.clone();
        tokio::spawn(async move {
            shutdown.await;
            let _ = sender.send(true);
        })
    };
    claim_loop(&worker, receiver.clone()).await;
    let _ = sender.send(true);
    let _ = shutdown_task.await;
    ticker.abort();
}

async fn claim_loop(worker: &Worker, mut receiver: tokio::sync::watch::Receiver<bool>) {
    let config = worker.config.clone();
    let mut running: HashMap<Uuid, (Uuid, Uuid)> = HashMap::new();
    let mut tasks: JoinSet<(ClaimedJob, Result<(), JobError>)> = JoinSet::new();
    loop {
        while tasks.len() < config.concurrency {
            match jobs::claim(&worker.db, &config.worker_id, &config.kinds).await {
                Ok(Some(job)) => {
                    tracing::info!(job_id = %job.id, kind = %job.kind, attempts = job.attempts, "job claimed");
                    running.insert(job.id, (job.org_id, job.project_id.unwrap_or(Uuid::nil())));
                    let worker = worker.clone();
                    let job_for_task = job.clone();
                    let heartbeat = Duration::from_secs(config.heartbeat_seconds);
                    let worker_id = config.worker_id.clone();
                    tasks.spawn(async move {
                        let beat = {
                            let worker = worker.clone();
                            let job = job_for_task.clone();
                            let worker_id = worker_id;
                            tokio::spawn(async move {
                                loop {
                                    tokio::time::sleep(heartbeat).await;
                                    match jobs::heartbeat(
                                        &worker.db,
                                        job.org_id,
                                        job.id,
                                        &worker_id,
                                    )
                                    .await
                                    {
                                        Ok(true) => {}
                                        Ok(false) => {
                                            tracing::warn!(job_id = %job.id, "job lease lost");
                                            break;
                                        }
                                        Err(error) => {
                                            tracing::warn!(job_id = %job.id, error = %error, "heartbeat failed");
                                        }
                                    }
                                }
                            })
                        };
                        let result = worker.handle(&job_for_task).await;
                        beat.abort();
                        (job_for_task, result)
                    });
                }
                Ok(None) => break,
                Err(error) => {
                    tracing::warn!(error = %error, "could not claim a job");
                    break;
                }
            }
        }

        if tasks.is_empty() {
            tokio::select! {
                () = wait_for_stop(&mut receiver) => break,
                () = tokio::time::sleep(config.poll_interval) => {}
            }
        } else {
            tokio::select! {
                () = wait_for_stop(&mut receiver) => break,
                outcome = tasks.join_next(), if !tasks.is_empty() => {
                    if let Some(outcome) = outcome {
                        finish(worker, outcome, &mut running).await;
                    }
                }
                () = tokio::time::sleep(config.poll_interval) => {}
            }
        }
    }
    // Stop claiming. Give running handlers the configured grace period, then abort whatever is
    // left and put its job back in the queue; the lease guard means a late writer cannot finish it.
    let timeout = Duration::from_secs(config.stop_timeout_seconds);
    let deadline = tokio::time::sleep(timeout);
    tokio::pin!(deadline);
    while !tasks.is_empty() {
        tokio::select! {
            outcome = tasks.join_next() => {
                if let Some(outcome) = outcome {
                    finish(worker, outcome, &mut running).await;
                }
            }
            () = &mut deadline => break,
        }
    }
    if !tasks.is_empty() {
        tracing::warn!(
            remaining = tasks.len(),
            "aborting jobs still running at shutdown"
        );
        tasks.abort_all();
        while tasks.join_next().await.is_some() {}
    }
    for (id, (org_id, _)) in running.drain() {
        match jobs::release(&worker.db, org_id, id, &config.worker_id).await {
            Ok(true) => tracing::info!(job_id = %id, "job returned to the queue on shutdown"),
            Ok(false) => {}
            Err(error) => tracing::error!(job_id = %id, error = %error, "could not release a job"),
        }
    }
}

async fn wait_for_stop(receiver: &mut tokio::sync::watch::Receiver<bool>) {
    if *receiver.borrow() {
        return;
    }
    let _ = receiver.changed().await;
}

async fn finish(
    worker: &Worker,
    outcome: Result<(ClaimedJob, Result<(), JobError>), tokio::task::JoinError>,
    running: &mut HashMap<Uuid, (Uuid, Uuid)>,
) {
    let (job, result) = match outcome {
        Ok(done) => done,
        Err(error) => {
            tracing::error!(error = %error, "a job task stopped unexpectedly; its lease will expire");
            return;
        }
    };
    running.remove(&job.id);
    match result {
        Ok(()) => {
            match jobs::succeed(&worker.db, job.org_id, job.id, &worker.config.worker_id).await {
                Ok(true) => {}
                Ok(false) => {
                    tracing::warn!(job_id = %job.id, "job finished after its lease was lost")
                }
                Err(error) => {
                    tracing::error!(job_id = %job.id, error = %error, "could not mark a job succeeded")
                }
            }
        }
        Err(error) => {
            if let Some(detail) = &error.detail {
                tracing::error!(job_id = %job.id, kind = %job.kind, code = error.code, detail = %detail, "job failed");
            } else {
                tracing::error!(job_id = %job.id, kind = %job.kind, code = error.code, "job failed");
            }
            let retry = error.retryable && job.attempts < worker.config.max_attempts;
            match jobs::fail(
                &worker.db,
                job.org_id,
                job.id,
                &worker.config.worker_id,
                error.code,
                retry,
            )
            .await
            {
                Ok(true) => {}
                Ok(false) => {
                    tracing::warn!(job_id = %job.id, "job failed after its lease was lost")
                }
                Err(error) => {
                    tracing::error!(job_id = %job.id, error = %error, "could not record a job failure")
                }
            }
        }
    }
}

/// Resolves on SIGINT or SIGTERM.
pub async fn shutdown_signal() {
    let ctrl_c = async {
        let _ = tokio::signal::ctrl_c().await;
    };
    #[cfg(unix)]
    let terminate = async {
        if let Ok(mut signal) =
            tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
        {
            signal.recv().await;
        }
    };
    #[cfg(not(unix))]
    let terminate = async {
        std::future::pending::<()>().await;
    };
    tokio::select! {
        () = ctrl_c => {}
        () = terminate => {}
    }
}

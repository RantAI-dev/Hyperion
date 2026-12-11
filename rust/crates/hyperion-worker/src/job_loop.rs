//! The job loop: claim with `FOR UPDATE SKIP LOCKED`, run up to `concurrency` handlers, heartbeat
//! their leases, turn a failure into a backoff or a failed row, and drain on shutdown.
use std::collections::HashMap;
use std::future::Future;
use std::panic::AssertUnwindSafe;
use std::time::Duration;

use futures::FutureExt;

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
                    tasks.spawn(async move {
                        let result =
                            run_supervised(&worker, &job_for_task, worker.handle(&job_for_task))
                                .await;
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

/// Runs one handler while its lease is extended, and stops extending it the moment either ends.
///
/// The beat is part of this future, not a detached task: a handler that panics unwinds through it,
/// which drops the beat with it. Without that the beat would keep the lease alive and the job would
/// never be reclaimed. The panic itself becomes a retryable `internal` failure, so the loop marks
/// the attempt failed instead of leaving the job `running`.
///
/// # Errors
/// Whatever the handler returns, or `internal` when it panicked.
pub async fn run_supervised<H>(
    worker: &Worker,
    job: &ClaimedJob,
    handler: H,
) -> Result<(), JobError>
where
    H: Future<Output = Result<(), JobError>>,
{
    let beat = async {
        heartbeat(worker, job).await;
        // A lease that is already lost is not worth extending, but this branch must never end the
        // handler: only the handler decides when the attempt is over.
        std::future::pending::<()>().await;
    };
    let attempt = async {
        tokio::pin!(beat);
        tokio::pin!(handler);
        tokio::select! {
            result = &mut handler => result,
            () = &mut beat => Err(JobError::internal("the lease beat ended before the handler")),
        }
    };
    match AssertUnwindSafe(attempt).catch_unwind().await {
        Ok(result) => result,
        Err(_) => Err(JobError::internal("the handler panicked")),
    }
}

/// Extends a running job's lease until it cannot: the lease was taken or the database answered with
/// an error, which is logged and tried again on the next beat.
async fn heartbeat(worker: &Worker, job: &ClaimedJob) {
    let interval = Duration::from_secs(worker.config.heartbeat_seconds.max(1));
    loop {
        tokio::time::sleep(interval).await;
        match jobs::heartbeat(&worker.db, job.org_id, job.id, &worker.config.worker_id).await {
            Ok(true) => {}
            Ok(false) => {
                tracing::warn!(job_id = %job.id, "job lease lost");
                return;
            }
            Err(error) => {
                tracing::warn!(job_id = %job.id, error = %error, "heartbeat failed");
            }
        }
    }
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
    finish_attempt(worker, &job, result).await;
}

/// Books what one attempt did: mark the job succeeded, or record the failure the lease allows.
pub async fn finish_attempt(worker: &Worker, job: &ClaimedJob, result: Result<(), JobError>) {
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
        Err(error) => record_failure(worker, job, &error).await,
    }
}

/// Records one failed attempt. The lease guard decides whether it is retried or finished; when it
/// is finished, the job row and whatever the job was working on are written in the same
/// transaction, so a run can never be left `running` by a job that will not run again.
async fn record_failure(worker: &Worker, job: &ClaimedJob, error: &JobError) {
    if error.lease_lost {
        tracing::warn!(job_id = %job.id, "job finished after its lease was lost; nothing was written");
        return;
    }
    if let Some(detail) = &error.detail {
        tracing::error!(job_id = %job.id, kind = %job.kind, code = error.code, detail = %detail, "job failed");
    } else {
        tracing::error!(job_id = %job.id, kind = %job.kind, code = error.code, "job failed");
    }
    let mut tx = match worker.db.tenant(job.org_id).await {
        Ok(tx) => tx,
        Err(error) => {
            tracing::error!(job_id = %job.id, error = %error, "could not open the job's transaction");
            return;
        }
    };
    let status = match jobs::fail_in(
        &mut tx,
        job.org_id,
        job.id,
        &worker.config.worker_id,
        error.code,
        error.retryable,
        error.retry_after.map(|delay| delay.as_secs_f64().max(1.0)),
    )
    .await
    {
        Ok(status) => status,
        Err(error) => {
            tracing::error!(job_id = %job.id, error = %error, "could not record a job failure");
            return;
        }
    };
    match status.as_deref() {
        None => {
            tracing::warn!(job_id = %job.id, "job failed after its lease was lost");
            return;
        }
        Some("failed") => {
            if let Err(error) = crate::give_up::on_give_up(&mut tx, job, error.code).await {
                // Without the row closed the run would stay `running`; rolling back keeps the job
                // running too, so the stale requeue gives it another chance.
                tracing::error!(job_id = %job.id, error = %error, "could not close what the job was working on");
                return;
            }
        }
        Some(_) => {}
    }
    if let Err(error) = tx.commit().await {
        tracing::error!(job_id = %job.id, error = %error, "could not commit a job failure");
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

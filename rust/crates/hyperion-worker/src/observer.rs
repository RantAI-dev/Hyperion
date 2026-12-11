//! The run observer the worker hands to `hyperion-eval`: it writes each finished trial and its
//! scores, advances progress and the cost, and notices a cancellation from the run row.
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use hyperion_core::TrialResult;
use hyperion_db::Db;
use hyperion_db::repo::{runs, trials, trials::NewTrial};
use hyperion_eval::{EvalError, RunObserver};
use uuid::Uuid;

/// Where one run's finished trials go.
pub struct DbObserver {
    db: Db,
    org_id: Uuid,
    project_id: Uuid,
    run_id: Uuid,
    /// The judge that scores every judge assertion of this run, when the project has one.
    judge_id: Option<Uuid>,
    cancelled: Arc<AtomicBool>,
}

impl DbObserver {
    #[must_use]
    pub fn new(
        db: Db,
        org_id: Uuid,
        project_id: Uuid,
        run_id: Uuid,
        judge_id: Option<Uuid>,
        cancelled: Arc<AtomicBool>,
    ) -> Self {
        Self {
            db,
            org_id,
            project_id,
            run_id,
            judge_id,
            cancelled,
        }
    }

    /// Polls the run row so the runner stops scheduling trials after a cancel.
    pub fn watch_cancellation(&self) -> tokio::task::JoinHandle<()> {
        let db = self.db.clone();
        let org_id = self.org_id;
        let run_id = self.run_id;
        let cancelled = Arc::clone(&self.cancelled);
        tokio::spawn(async move {
            loop {
                if let Ok(mut tx) = db.tenant(org_id).await {
                    if let Ok(Some(run)) = runs::get(&mut tx, org_id, run_id).await
                        && run.status == "cancelled"
                    {
                        cancelled.store(true, Ordering::SeqCst);
                    }
                    let _ = tx.commit().await;
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
            }
        })
    }
}

#[async_trait::async_trait]
impl RunObserver for DbObserver {
    async fn trial_finished(
        &self,
        trial: &TrialResult,
        done: u32,
        total: u32,
    ) -> Result<(), EvalError> {
        let mut tx = self
            .db
            .tenant(self.org_id)
            .await
            .map_err(|error| EvalError::Observer(error.to_string()))?;
        let target_cost = trial
            .output
            .as_ref()
            .and_then(|output| output.cost_micro_usd);
        // A trial is priced only when both halves are: one unpriced call makes its total unknown.
        let cost = match (target_cost, trial.judge_cost_micro_usd) {
            (Some(target), Some(judge)) => Some(target.saturating_add(judge)),
            _ => None,
        };
        let latency = trial.output.as_ref().map(|output| output.latency_ms as i64);
        let trace_id = trial
            .output
            .as_ref()
            .and_then(|output| output.trace_id.as_deref());
        let inserted = trials::insert_or_ignore(
            &mut tx,
            NewTrial {
                org_id: self.org_id,
                project_id: self.project_id,
                run_id: self.run_id,
                case_key: &trial.case_key,
                index: trial.index,
                output: trial.output.as_ref(),
                is_passed: trial.is_passed,
                error: trial.error.as_deref(),
                latency_ms: latency,
                cost_micro_usd: cost.map(|cost| cost.0),
                judge_cost_micro_usd: trial.judge_cost_micro_usd.map(|cost| cost.0),
                trace_id,
                judge_id: self.judge_id,
                scores: &trial.scores,
            },
        )
        .await
        .map_err(|error| EvalError::Observer(error.to_string()))?;
        let done = i32::try_from(done).unwrap_or(i32::MAX);
        let total = i32::try_from(total).unwrap_or(i32::MAX);
        runs::set_progress(&mut tx, self.org_id, self.run_id, done, total)
            .await
            .map_err(|error| EvalError::Observer(error.to_string()))?;
        if inserted.is_some() {
            runs::add_cost(&mut tx, self.org_id, self.run_id, cost.map(|cost| cost.0))
                .await
                .map_err(|error| EvalError::Observer(error.to_string()))?;
        }
        tx.commit()
            .await
            .map_err(|error| EvalError::Observer(error.to_string()))?;
        Ok(())
    }

    fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::SeqCst)
    }
}

//! `online_eval` for a whole conversation: build the session's messages in start order, wait until
//! the conversation has been idle, and score it once with every session-scoped evaluator that is
//! due. The state table's arrival watermark is what makes a later or mid-scoring trace due again.
use std::collections::{BTreeMap, HashMap};

use chrono::{DateTime, TimeDelta, Utc};
use hyperion_core::{
    Assertion, CaseInput, CasePolicy, CaseSpec, Message, MetricFamily, Role, RuleContext,
    TargetOutput, evaluate_rule,
};
use hyperion_db::models::library::Judge;
use hyperion_db::models::monitor::OnlineEvaluator;
use hyperion_db::models::ops::ClaimedJob;
use hyperion_db::models::trace::Trace;
use hyperion_db::repo::{judges, online_evaluators, online_session_evals, scores, traces};
use hyperion_providers::HttpCodeScorer;
use uuid::Uuid;

use crate::error::JobError;
use crate::payloads;
use crate::secrets::Resolver;
use crate::worker::Worker;

use super::eval_run::{check_lease, secrets_for};
use super::online_eval::{Scored, matches_filter, score_with_code, score_with_judge};

/// How many of the newest traces one session score reads. Longer conversations are scored on their
/// most recent part and the reason says so.
const MAX_SESSION_TRACES: usize = 200;

/// What one evaluator's attempt concluded, before the watermark-guarded write.
struct Mark {
    evaluator_id: Uuid,
    outcome: &'static str,
    score: Option<Scored>,
}

/// Scores one session with every matching session-scoped evaluator.
///
/// # Errors
/// `not_found` when the session is not this tenant's; a transient error when a judge call failed
/// after the marks before it were written; a lease-lost outcome when another worker owns the job.
pub async fn handle(worker: &Worker, job: &ClaimedJob, session_id: &str) -> Result<(), JobError> {
    let org_id = job.org_id;
    let loaded = read(worker, job, session_id).await?;
    let newest = newest_arrival(&loaded.traces).ok_or_else(JobError::not_found)?;
    let conversation = conversation(&loaded.traces);
    let output = TargetOutput {
        text: conversation.last_assistant.clone(),
        ..TargetOutput::default()
    };
    let case = CaseSpec {
        key: "session".to_owned(),
        description: None,
        input: Some(CaseInput::Messages(conversation.messages.clone())),
        simulate: None,
        attack: None,
        vars: BTreeMap::new(),
        expected: None,
        context: Vec::new(),
        assert: Vec::new(),
        tags: newest.tags.clone(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: Some(newest.trace_id.clone()),
    };
    let now = loaded.now;
    let mut transient: Option<JobError> = None;
    let mut marks: Vec<Mark> = Vec::new();
    for evaluator in &loaded.evaluators {
        if evaluator.scope != "session" || !evaluator.is_enabled {
            continue;
        }
        if let Some(through) = loaded.through.get(&evaluator.id) {
            let newer =
                loaded.watermark > through.created_at || loaded.trace_count > through.trace_count;
            let judge_changed = match evaluator.judge_id {
                Some(_) => loaded
                    .chosen
                    .get(&evaluator.id)
                    .and_then(Option::as_ref)
                    .is_some_and(|judge| judge.updated_at > through.updated_at),
                None => loaded
                    .max_judge_updated_at
                    .is_some_and(|at| at > through.updated_at),
            };
            let config_changed = through.outcome == "failed"
                && (evaluator.updated_at > through.updated_at
                    || judge_changed
                    || loaded
                        .secrets_updated_at
                        .is_some_and(|at| at > through.updated_at));
            // Only skip when neither the conversation nor a failed attempt's configuration moved;
            // a skipped session is re-checked because the filter or sample may now accept it.
            if !newer && !config_changed && through.outcome != "skipped" {
                continue;
            }
        }
        // Not idle yet is not terminal: leave no mark, so the session stays due once it is.
        if !is_idle(evaluator, newest.created_at, now) {
            continue;
        }
        if !loaded.sampled.get(&evaluator.id).copied().unwrap_or(false)
            || !matches_filter(&evaluator.filter, newest)
        {
            marks.push(Mark {
                evaluator_id: evaluator.id,
                outcome: "skipped",
                score: None,
            });
            continue;
        }
        let Some(assertion) = loaded.assertions.get(&evaluator.id) else {
            // Stored past the API with an assertion the parser refuses: terminal, so record it
            // rather than retrying the same invalid row every minute.
            marks.push(Mark {
                evaluator_id: evaluator.id,
                outcome: "failed",
                score: None,
            });
            continue;
        };
        let judge = loaded
            .chosen
            .get(&evaluator.id)
            .and_then(Option::as_ref)
            .or(loaded.default_judge.as_ref());
        let result = match assertion.kind.family() {
            // The eval runner gives a message case the last user message here until the judge
            // request carries the conversation; the structured turns are in `case.input`.
            MetricFamily::Judge => {
                score_with_judge(
                    worker,
                    judge,
                    &loaded.secrets,
                    &conversation.last_user,
                    &output,
                    assertion,
                    Some(&conversation.messages),
                )
                .await
            }
            MetricFamily::Code => match loaded.code_scorer.as_ref() {
                Some(scorer) => Ok(score_with_code(scorer, assertion, &case, &output).await),
                None => {
                    // `read` already wrote the failed marks for a scorer that could not be built.
                    continue;
                }
            },
            MetricFamily::Rule => evaluate_rule(
                assertion,
                &RuleContext {
                    output: &output,
                    case: &case,
                },
            )
            .map(|score| (score, None, Some(0)))
            .ok_or_else(|| JobError::broken("the assertion is not a rule")),
        };
        match result {
            Ok((mut score, judge_id, cost_micro_usd)) => {
                if conversation.is_truncated {
                    score.reason = Some(match score.reason {
                        Some(reason) => format!(
                            "{reason} The session was truncated to its most recent {MAX_SESSION_TRACES} traces."
                        ),
                        None => format!(
                            "The session was truncated to its most recent {MAX_SESSION_TRACES} traces."
                        ),
                    });
                }
                marks.push(Mark {
                    evaluator_id: evaluator.id,
                    outcome: "scored",
                    score: Some(Scored {
                        evaluator_id: evaluator.id,
                        score,
                        judge_id,
                        cost_micro_usd,
                    }),
                });
            }
            Err(error) if error.retryable => {
                // Transient failures retry through the job queue; no mark, so the session stays
                // due for this evaluator until an attempt succeeds or fails terminally.
                transient = Some(error);
            }
            Err(_) => marks.push(Mark {
                evaluator_id: evaluator.id,
                outcome: "failed",
                score: None,
            }),
        }
    }

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    check_lease(&mut tx, job, worker).await?;
    for mark in &marks {
        // A newer attempt may have recorded a larger watermark while the judge was called. Only the
        // attempt whose watermark is still the newest writes its score.
        let applied = online_session_evals::record(
            &mut tx,
            &online_session_evals::NewSessionEval {
                org_id,
                project_id: loaded.project_id,
                online_evaluator_id: mark.evaluator_id,
                session_id,
                through_created_at: loaded.watermark,
                through_trace_count: loaded.trace_count,
                outcome: mark.outcome,
            },
        )
        .await
        .map_err(JobError::from)?;
        if !applied {
            continue;
        }
        let Some(done) = &mark.score else {
            continue;
        };
        let new = scores::NewScore {
            org_id,
            project_id: loaded.project_id,
            run_id: None,
            trial_id: None,
            trace_id: None,
            session_id: Some(session_id),
            span_id: None,
            metric: &done.score.metric,
            value: done.score.value,
            is_passed: done.score.is_passed,
            source: done.score.source,
            reason: done.score.reason.as_deref(),
            judge_id: done.judge_id,
            user_id: None,
            online_evaluator_id: Some(done.evaluator_id),
            cost_micro_usd: done.cost_micro_usd,
            assertion: Some(&done.score.assertion),
        };
        scores::upsert_session(&mut tx, &new)
            .await
            .map_err(JobError::from)?;
    }
    tx.commit().await.map_err(JobError::from)?;
    match transient {
        Some(error) => Err(error),
        None => Ok(()),
    }
}

/// Everything the judge calls need, read in one transaction that closes before the first call.
struct Loaded {
    project_id: Uuid,
    traces: Vec<Trace>,
    evaluators: Vec<OnlineEvaluator>,
    assertions: HashMap<Uuid, Assertion>,
    sampled: HashMap<Uuid, bool>,
    code_scorer: Option<HttpCodeScorer>,
    secrets: Resolver,
    default_judge: Option<Judge>,
    chosen: BTreeMap<Uuid, Option<Judge>>,
    /// Newest `traces.created_at` read; a later arrival is greater than this.
    watermark: DateTime<Utc>,
    /// How many of the session's traces this attempt read.
    trace_count: i32,
    /// The database's clock at read time; idleness must not depend on the worker host.
    now: DateTime<Utc>,
    /// The newest arrival and count each evaluator already handled.
    through: HashMap<Uuid, online_session_evals::Watermark>,
    /// The latest project judge and secret updates, for a failed state's configuration check.
    max_judge_updated_at: Option<DateTime<Utc>>,
    secrets_updated_at: Option<DateTime<Utc>>,
}

async fn read(worker: &Worker, job: &ClaimedJob, session_id: &str) -> Result<Loaded, JobError> {
    let org_id = job.org_id;
    let project_id = job.project_id.ok_or_else(JobError::not_found)?;
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let traces = traces::list_for_session(&mut tx, org_id, project_id, session_id)
        .await
        .map_err(JobError::from)?;
    let watermark = traces
        .iter()
        .map(|trace| trace.created_at)
        .max()
        .ok_or_else(JobError::not_found)?;
    let trace_count = i32::try_from(traces.len()).unwrap_or(i32::MAX);
    let now = sqlx::query_scalar::<_, DateTime<Utc>>("select now()")
        .fetch_one(&mut *tx)
        .await
        .map_err(JobError::from)?;
    let through = online_session_evals::through_for_session(&mut tx, org_id, session_id)
        .await
        .map_err(JobError::from)?;
    let max_judge_updated_at = sqlx::query_scalar::<_, Option<DateTime<Utc>>>(
        "select max(updated_at) from judges where org_id = $1 and project_id = $2",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(JobError::from)?;
    let secrets_updated_at = sqlx::query_scalar::<_, Option<DateTime<Utc>>>(
        "select max(updated_at) from secrets where org_id = $1 and project_id = $2",
    )
    .bind(org_id)
    .bind(project_id)
    .fetch_one(&mut *tx)
    .await
    .map_err(JobError::from)?;
    let evaluators = online_evaluators::list_enabled(&mut tx, org_id, project_id)
        .await
        .map_err(JobError::from)?;
    let secrets = secrets_for(worker, &mut tx, org_id, project_id).await?;
    let mut assertions = HashMap::new();
    for evaluator in &evaluators {
        if evaluator.scope == "session"
            && let Ok(assertion) = payloads::assertion(&evaluator.assertion)
        {
            assertions.insert(evaluator.id, assertion);
        }
    }
    let ready: Vec<Assertion> = assertions.values().cloned().collect();
    let code_scorer = match HttpCodeScorer::new(
        worker.client.clone(),
        worker.config.egress.clone(),
        &secrets,
        &ready,
    ) {
        Ok(scorer) => Some(scorer),
        Err(error) => {
            // A code scorer that cannot be built is a configuration failure: record it for every
            // code evaluator so the session is not retried every minute. A later evaluator,
            // judge or secret update makes it due again.
            for evaluator in &evaluators {
                let is_code = evaluator.scope == "session"
                    && assertions
                        .get(&evaluator.id)
                        .is_some_and(|assertion| assertion.kind.family() == MetricFamily::Code);
                if is_code {
                    online_session_evals::record(
                        &mut tx,
                        &online_session_evals::NewSessionEval {
                            org_id,
                            project_id,
                            online_evaluator_id: evaluator.id,
                            session_id,
                            through_created_at: watermark,
                            through_trace_count: trace_count,
                            outcome: "failed",
                        },
                    )
                    .await
                    .map_err(JobError::from)?;
                }
            }
            tracing::warn!(
                project_id = %project_id,
                session_id = %session_id,
                error = %error,
                "could not build a session code scorer"
            );
            None
        }
    };
    let mut sampled = HashMap::new();
    for evaluator in &evaluators {
        if evaluator.scope == "session" {
            let decision = online_session_evals::sampled(
                &mut tx,
                evaluator.id,
                session_id,
                evaluator.sample_rate,
            )
            .await
            .map_err(JobError::from)?;
            sampled.insert(evaluator.id, decision);
        }
    }
    let default_judge = judges::default_for_project(&mut tx, org_id, project_id)
        .await
        .map_err(JobError::from)?;
    let mut chosen: BTreeMap<Uuid, Option<Judge>> = BTreeMap::new();
    for evaluator in &evaluators {
        if evaluator.scope == "session"
            && let Some(id) = evaluator.judge_id
        {
            let found = judges::get(&mut tx, org_id, id)
                .await
                .map_err(JobError::from)?;
            chosen.insert(evaluator.id, found);
        }
    }
    tx.commit().await.map_err(JobError::from)?;
    Ok(Loaded {
        project_id,
        traces,
        evaluators,
        assertions,
        sampled,
        code_scorer,
        secrets,
        default_judge,
        chosen,
        watermark,
        trace_count,
        now,
        through,
        max_judge_updated_at,
        secrets_updated_at,
    })
}

/// The trace that arrived last, which is what the filter and the idle window look at.
fn newest_arrival(traces: &[Trace]) -> Option<&Trace> {
    traces.iter().max_by(|left, right| {
        left.created_at
            .cmp(&right.created_at)
            .then(left.id.cmp(&right.id))
    })
}

/// The conversation an assertion sees: each trace's input as a user turn and its output as an
/// assistant turn, oldest first. A trace with neither contributes nothing.
struct Conversation {
    messages: Vec<Message>,
    last_assistant: String,
    last_user: String,
    is_truncated: bool,
}

fn conversation(traces: &[Trace]) -> Conversation {
    let start = traces.len().saturating_sub(MAX_SESSION_TRACES);
    let is_truncated = start > 0;
    let mut messages = Vec::new();
    for trace in traces.iter().skip(start) {
        if let Some(input) = trace.input.as_deref().filter(|text| !text.is_empty()) {
            messages.push(Message {
                role: Role::User,
                content: input.to_owned(),
                ..Default::default()
            });
        }
        if let Some(output) = trace.output.as_deref().filter(|text| !text.is_empty()) {
            messages.push(Message {
                role: Role::Assistant,
                content: output.to_owned(),
                ..Default::default()
            });
        }
    }
    let last_assistant = messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .map_or_else(String::new, |message| message.content.clone());
    let last_user = messages
        .iter()
        .rev()
        .find(|message| message.role == Role::User)
        .map_or_else(String::new, |message| message.content.clone());
    Conversation {
        messages,
        last_assistant,
        last_user,
        is_truncated,
    }
}

/// A session is due for this evaluator once its newest arrival is older than the idle window.
fn is_idle(evaluator: &OnlineEvaluator, newest_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let idle = TimeDelta::try_minutes(i64::from(evaluator.session_idle_minutes))
        .unwrap_or_else(|| TimeDelta::try_hours(1).unwrap_or_default());
    now - newest_at >= idle
}

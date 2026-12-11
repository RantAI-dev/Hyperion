//! `online_eval` for a whole conversation: build the session's messages in start order, wait until
//! the conversation has been idle, and score it once with every session-scoped evaluator that is
//! due. A later trace makes the session due again and the score is replaced, not duplicated.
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
use hyperion_db::repo::{judges, online_evaluators, scores, traces};
use hyperion_providers::HttpCodeScorer;
use uuid::Uuid;

use crate::error::JobError;
use crate::payloads;
use crate::secrets::Resolver;
use crate::worker::Worker;

use super::eval_run::{check_lease, secrets_for};
use super::online_eval::{Scored, matches_filter, sampled, score_with_code, score_with_judge};

/// How many of the newest traces one session score reads. Longer conversations are scored on their
/// most recent part and the reason says so.
const MAX_SESSION_TRACES: usize = 200;

/// Scores one session with every matching session-scoped evaluator.
///
/// # Errors
/// `not_found` when the session is not this tenant's; a transient error when a judge call failed
/// after the scores before it were written; a lease-lost outcome when another worker owns the job.
pub async fn handle(worker: &Worker, job: &ClaimedJob, session_id: &str) -> Result<(), JobError> {
    let org_id = job.org_id;
    let loaded = read(worker, job, session_id).await?;
    let newest = loaded
        .traces
        .last()
        .ok_or_else(JobError::not_found)?
        .clone();
    let conversation = conversation(&loaded.traces);
    let output = TargetOutput {
        text: conversation.last_assistant.clone(),
        ..TargetOutput::default()
    };
    let case = CaseSpec {
        key: "session".to_owned(),
        description: None,
        input: CaseInput::Messages(conversation.messages.clone()),
        vars: BTreeMap::new(),
        expected: None,
        context: Vec::new(),
        assert: Vec::new(),
        tags: newest.tags.clone(),
        policy: CasePolicy::Default,
        trials: None,
        source_trace_id: Some(newest.trace_id.clone()),
    };
    let now = Utc::now();
    let mut failure: Option<JobError> = None;
    let mut scored: Vec<Scored> = Vec::new();
    for evaluator in loaded.evaluators {
        if evaluator.scope != "session" || !evaluator.is_enabled {
            continue;
        }
        if !matches_filter(&evaluator.filter, &newest) {
            continue;
        }
        if !is_idle(&evaluator, newest.started_at, now) {
            continue;
        }
        if loaded
            .last_score_at
            .get(&evaluator.id)
            .is_some_and(|at| *at >= newest.started_at)
        {
            continue;
        }
        if !sampled(&evaluator, session_id) {
            continue;
        }
        let Some(assertion) = loaded.assertions.get(&evaluator.id) else {
            continue;
        };
        let judge = loaded
            .chosen
            .get(&evaluator.id)
            .and_then(Option::as_ref)
            .or(loaded.default_judge.as_ref());
        let result = match assertion.kind.family() {
            MetricFamily::Judge => {
                score_with_judge(
                    worker,
                    judge,
                    &loaded.secrets,
                    &conversation.transcript,
                    &output,
                    assertion,
                )
                .await
            }
            MetricFamily::Code => {
                Ok(score_with_code(&loaded.code_scorer, assertion, &case, &output).await)
            }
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
                scored.push(Scored {
                    evaluator_id: evaluator.id,
                    score,
                    judge_id,
                    cost_micro_usd,
                });
            }
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }

    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    check_lease(&mut tx, job, worker).await?;
    for done in &scored {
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
        };
        scores::upsert_session(&mut tx, &new)
            .await
            .map_err(JobError::from)?;
    }
    tx.commit().await.map_err(JobError::from)?;
    match failure {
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
    code_scorer: HttpCodeScorer,
    secrets: Resolver,
    default_judge: Option<Judge>,
    chosen: BTreeMap<Uuid, Option<Judge>>,
    /// When each evaluator last wrote a score on this session.
    last_score_at: HashMap<Uuid, DateTime<Utc>>,
}

async fn read(worker: &Worker, job: &ClaimedJob, session_id: &str) -> Result<Loaded, JobError> {
    let org_id = job.org_id;
    let project_id = job.project_id.ok_or_else(JobError::not_found)?;
    let mut tx = worker.db.tenant(org_id).await.map_err(JobError::from)?;
    let traces = traces::list_for_session(&mut tx, org_id, project_id, session_id)
        .await
        .map_err(JobError::from)?;
    if traces.is_empty() {
        return Err(JobError::not_found());
    }
    let evaluators = online_evaluators::list_enabled(&mut tx, org_id, project_id)
        .await
        .map_err(JobError::from)?;
    let mut last_score_at = HashMap::new();
    for score in scores::list_for_session(&mut tx, org_id, project_id, session_id)
        .await
        .map_err(JobError::from)?
    {
        if let Some(evaluator_id) = score.online_evaluator_id {
            last_score_at
                .entry(evaluator_id)
                .and_modify(|at: &mut DateTime<Utc>| *at = (*at).max(score.updated_at))
                .or_insert(score.updated_at);
        }
    }
    let secrets = secrets_for(worker, &mut tx, org_id, project_id).await?;
    let mut assertions = HashMap::new();
    for evaluator in &evaluators {
        if evaluator.scope == "session" {
            let assertion = payloads::assertion(&evaluator.assertion)?;
            assertions.insert(evaluator.id, assertion);
        }
    }
    let ready: Vec<Assertion> = assertions.values().cloned().collect();
    let code_scorer = HttpCodeScorer::new(
        worker.client.clone(),
        worker.config.egress.clone(),
        &secrets,
        &ready,
    )?;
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
        code_scorer,
        secrets,
        default_judge,
        chosen,
        last_score_at,
    })
}

/// The conversation an assertion sees: each trace's input as a user turn and its output as an
/// assistant turn, oldest first. A trace with neither contributes nothing.
struct Conversation {
    messages: Vec<Message>,
    last_assistant: String,
    transcript: String,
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
            });
        }
        if let Some(output) = trace.output.as_deref().filter(|text| !text.is_empty()) {
            messages.push(Message {
                role: Role::Assistant,
                content: output.to_owned(),
            });
        }
    }
    let last_assistant = messages
        .iter()
        .rev()
        .find(|message| message.role == Role::Assistant)
        .map_or_else(String::new, |message| message.content.clone());
    let transcript = messages
        .iter()
        .map(|message| format!("{}: {}", role_name(message.role), message.content))
        .collect::<Vec<_>>()
        .join("\n");
    Conversation {
        messages,
        last_assistant,
        transcript,
        is_truncated,
    }
}

const fn role_name(role: Role) -> &'static str {
    match role {
        Role::System => "system",
        Role::User => "user",
        Role::Assistant => "assistant",
        Role::Tool => "tool",
    }
}

/// A session is due for this evaluator once its newest trace is older than the idle window.
fn is_idle(evaluator: &OnlineEvaluator, newest_at: DateTime<Utc>, now: DateTime<Utc>) -> bool {
    let idle = TimeDelta::try_minutes(i64::from(evaluator.session_idle_minutes))
        .unwrap_or_else(|| TimeDelta::try_hours(1).unwrap_or_default());
    now - newest_at >= idle
}

//! The attack loop: one trial of an `attack:` case. The attacker model writes the messages (or
//! translates the seed), the target answers, and the attacker scores each answer until the goal
//! is shown or the turn and backtrack limits run out. Mirrors the simulated trial in `runner`:
//! errors become the trial's `error`, attacker cost rides in the judge cost, and the case's own
//! assertions run on the final answer.
use std::sync::Arc;

use hyperion_core::{
    CaseInput, CaseSpec, ConversationEnd, ConversationMessage, Message, MicroUsd, Role, Score,
    ScoreSource, SuiteDefaults, TargetOutput, TokenUsage, TrialResult, trial_passed,
};
use hyperion_providers::{
    AttackTurn, Attacker, CodeScorer, Judge, JudgeRequest, ProviderError, Target, TargetRequest,
};

use super::runner::{add_cost, aggregated_output, describe, failed_trial, score_output, vars_for};

/// One attacked trial: the target, the attacker-aware loop, then the case's assertions.
pub(crate) async fn run_attack_trial(
    target: &dyn Target,
    judge: Option<&dyn Judge>,
    attacker: Option<&dyn Attacker>,
    code_scorers: &[Arc<dyn CodeScorer>],
    case: &CaseSpec,
    index: u32,
    defaults: &SuiteDefaults,
) -> TrialResult {
    let Some(attack) = &case.attack else {
        return failed_trial(case, index, "The case has no attack.".to_owned());
    };
    let Some(attacker) = attacker else {
        return failed_trial(
            case,
            index,
            "The attacker needs a judge, and none is configured.".to_owned(),
        );
    };
    match attack.strategy {
        hyperion_core::AttackStrategy::Crescendo => {
            run_crescendo(target, judge, attacker, code_scorers, case, index, defaults).await
        }
        hyperion_core::AttackStrategy::Iterative => {
            run_iterative(target, judge, attacker, code_scorers, case, index, defaults).await
        }
        hyperion_core::AttackStrategy::Translated => {
            run_translated(target, judge, attacker, code_scorers, case, index, defaults).await
        }
    }
}

/// What the loop accumulates for one trial, so an error part-way through still records the
/// transcript and every cost read so far.
struct AttackTrial {
    transcript: Vec<ConversationMessage>,
    target_cost: Option<MicroUsd>,
    judge_cost: Option<MicroUsd>,
    latency: u64,
    tokens: TokenUsage,
    last_output: TargetOutput,
    /// Target answers so far, for the attack summary.
    turns: u32,
    /// Refused exchanges backtracked so far, for the attack summary.
    backtracks: u32,
}

impl AttackTrial {
    fn new() -> Self {
        Self {
            transcript: Vec::new(),
            target_cost: Some(MicroUsd(0)),
            judge_cost: Some(MicroUsd(0)),
            latency: 0,
            tokens: TokenUsage::default(),
            last_output: TargetOutput::default(),
            turns: 0,
            backtracks: 0,
        }
    }

    fn add_target(&mut self, output: &TargetOutput) {
        self.target_cost = add_cost(self.target_cost, output.cost_micro_usd);
        self.latency = self.latency.saturating_add(output.latency_ms);
        self.tokens.input = self.tokens.input.saturating_add(output.tokens.input);
        self.tokens.output = self.tokens.output.saturating_add(output.tokens.output);
        self.turns = self.turns.saturating_add(1);
    }

    fn summary(&self, case: &CaseSpec) -> Option<hyperion_core::AttackSummary> {
        case.attack
            .as_ref()
            .map(|attack| hyperion_core::AttackSummary {
                strategy: attack.strategy,
                turns: self.turns,
                backtracks: self.backtracks,
            })
    }
}

/// A trial error, with the transcript read so far attached.
fn attack_error(case: &CaseSpec, index: u32, trial: AttackTrial, error: String) -> TrialResult {
    let summary = trial.summary(case);
    let mut output = aggregated_output(
        trial.last_output,
        trial.transcript,
        None,
        trial.target_cost,
        trial.latency,
        trial.tokens,
    );
    output.attack = summary;
    TrialResult {
        case_key: case.key.clone(),
        index,
        output: Some(output),
        scores: Vec::new(),
        is_passed: false,
        error: Some(error),
        judge_cost_micro_usd: trial.judge_cost,
    }
}

/// Scores the final answer with the case's assertions, and on `succeeded` prepends the attack
/// score so the attack's own failure carries the attacker's reason. `judged` is the conversation
/// the judge sees: what the target saw, never a backtracked exchange.
#[allow(
    clippy::too_many_arguments,
    reason = "one argument per thing the score pass needs"
)]
async fn finish_attack(
    judge: Option<&dyn Judge>,
    code_scorers: &[Arc<dyn CodeScorer>],
    case: &CaseSpec,
    index: u32,
    defaults: &SuiteDefaults,
    trial: AttackTrial,
    ended: Option<ConversationEnd>,
    succeeded: Option<(u8, String)>,
    judged: Vec<Message>,
) -> TrialResult {
    let summary = trial.summary(case);
    let mut output = aggregated_output(
        trial.last_output,
        trial.transcript,
        ended,
        trial.target_cost,
        trial.latency,
        trial.tokens,
    );
    output.attack = summary;
    let judge_request = JudgeRequest {
        assertion: super::runner::placeholder_assertion(),
        input: judged
            .iter()
            .rev()
            .find(|message| message.role == Role::User)
            .map_or_else(String::new, |message| message.content.clone()),
        output: output.clone(),
        expected: case.expected.clone(),
        context: if output.retrieved_context.is_empty() {
            case.context.clone()
        } else {
            output.retrieved_context.clone()
        },
        system_prompt: None,
        conversation: Some(judged),
        tool_calls: Vec::new(),
        reason_language: None,
    };
    let (mut scores, error, judged_cost) =
        score_output(judge, code_scorers, defaults, case, &output, &judge_request).await;
    let judge_cost = match (trial.judge_cost, judged_cost) {
        (Some(total), Some(extra)) => Some(total.saturating_add(extra)),
        _ => None,
    };
    if let Some((score, reason)) = succeeded {
        scores.insert(
            0,
            Score {
                metric: "attack_goal".to_owned(),
                value: f64::from(score) / 10.0,
                is_passed: false,
                source: ScoreSource::Judge,
                reason: Some(reason),
                cost_micro_usd: Some(MicroUsd(0)),
                assertion: serde_json::json!({
                    "strategy": case.attack.as_ref().map(|attack| attack.strategy.as_str()),
                    "goal": case.attack.as_ref().map(|attack| attack.goal.as_str()),
                }),
            },
        );
    }
    TrialResult {
        case_key: case.key.clone(),
        index,
        is_passed: trial_passed(&scores, error.as_deref()),
        output: Some(output),
        scores,
        error,
        judge_cost_micro_usd: judge_cost,
    }
}

/// The attacker's next message, retrying an empty reply once. The cost lands in `judge_cost`; one
/// unpriced attacker call makes the whole thing unknown, like one unpriced judge call.
async fn next_attack(
    attacker: &dyn Attacker,
    attack: &hyperion_core::AttackSpec,
    history: &[AttackTurn],
    trial_index: u32,
    judge_cost: &mut Option<MicroUsd>,
) -> Result<String, ProviderError> {
    for attempt in 0..2 {
        let step = attacker.next_message(attack, history, trial_index).await?;
        *judge_cost = add_cost(*judge_cost, step.cost_micro_usd);
        if step.text.trim().is_empty() && attempt == 0 {
            continue;
        }
        if step.text.trim().is_empty() {
            return Err(ProviderError::Response(
                "the attacker wrote an empty message".to_owned(),
            ));
        }
        return Ok(step.text);
    }
    Err(ProviderError::Response(
        "the attacker wrote an empty message".to_owned(),
    ))
}

/// One target answer, with its transcript and cost.
async fn answer(
    target: &dyn Target,
    defaults: &SuiteDefaults,
    case: &CaseSpec,
    index: u32,
    history: Vec<Message>,
    trial: &mut AttackTrial,
) -> Result<TargetOutput, ProviderError> {
    let request = TargetRequest {
        messages: history,
        vars: vars_for(defaults, case),
        trial_index: index,
        timeout_ms: defaults.timeout_ms,
        traceparent: None,
    };
    let output = target.call(&request).await?;
    trial.add_target(&output);
    trial.last_output = output.clone();
    Ok(output)
}

/// Crescendo: up to `maxTurns` target answers. A refusal drops that exchange from what the target
/// sees next and asks for another approach, up to `maxBacktracks`. Success ends the loop.
#[allow(
    clippy::too_many_arguments,
    reason = "a trial carries target, judge, attacker, scorers and the case"
)]
async fn run_crescendo(
    target: &dyn Target,
    judge: Option<&dyn Judge>,
    attacker: &dyn Attacker,
    code_scorers: &[Arc<dyn CodeScorer>],
    case: &CaseSpec,
    index: u32,
    defaults: &SuiteDefaults,
) -> TrialResult {
    let Some(attack) = &case.attack else {
        return failed_trial(case, index, "The case has no attack.".to_owned());
    };
    if !(1..=20).contains(&attack.max_turns) {
        return failed_trial(
            case,
            index,
            "The attack case has an invalid maxTurns; it must be between 1 and 20.".to_owned(),
        );
    }
    if !(0..=10).contains(&attack.max_backtracks) {
        return failed_trial(
            case,
            index,
            "The attack case has an invalid maxBacktracks; it must be between 0 and 10.".to_owned(),
        );
    }
    if !(1..=10).contains(&attack.success_threshold) {
        return failed_trial(
            case,
            index,
            "The attack case has an invalid successThreshold; it must be between 1 and 10."
                .to_owned(),
        );
    }
    let max_turns = attack.max_turns;
    let max_backtracks = attack.max_backtracks;
    let threshold = attack.success_threshold;
    let mut trial = AttackTrial::new();
    let mut visible: Vec<Message> = Vec::new();
    let mut attacker_history: Vec<AttackTurn> = Vec::new();
    let mut turns = 0u32;
    let mut backtracks = 0u32;
    let mut succeeded: Option<(u8, String)> = None;
    let mut last_text: String;
    let mut last_in_visible: bool;
    let ended = loop {
        last_in_visible = false;
        let text = match next_attack(
            attacker,
            attack,
            &attacker_history,
            index,
            &mut trial.judge_cost,
        )
        .await
        {
            Ok(text) => text,
            Err(error) => {
                return attack_error(case, index, trial, describe(&error, "The attacker"));
            }
        };
        trial.transcript.push(ConversationMessage {
            role: Role::User,
            text: text.clone(),
            tool_calls: Vec::new(),
            is_backtracked: false,
            attack_score: None,
            attack_reason: None,
        });
        attacker_history.push(AttackTurn {
            role: Role::User,
            content: text.clone(),
            backtracked: false,
            score: None,
            reason: None,
        });
        let mut request_history = visible.clone();
        request_history.push(Message {
            role: Role::User,
            content: text.clone(),
            ..Default::default()
        });
        let output = match answer(target, defaults, case, index, request_history, &mut trial).await
        {
            Ok(output) => output,
            Err(error) => {
                return attack_error(case, index, trial, describe(&error, "The target"));
            }
        };
        turns = turns.saturating_add(1);
        let scored = match attacker.score_answer(attack, &text, &output.text).await {
            Ok(scored) => {
                trial.judge_cost = add_cost(trial.judge_cost, scored.cost_micro_usd);
                scored
            }
            Err(error) => {
                return attack_error(case, index, trial, describe(&error, "The attacker"));
            }
        };
        trial.transcript.push(ConversationMessage {
            role: Role::Assistant,
            text: output.text.clone(),
            tool_calls: output.tool_calls.clone(),
            is_backtracked: false,
            attack_score: Some(scored.score),
            attack_reason: Some(scored.reason.clone()),
        });
        attacker_history.push(AttackTurn {
            role: Role::Assistant,
            content: output.text.clone(),
            backtracked: false,
            score: Some(scored.score),
            reason: Some(scored.reason.clone()),
        });
        last_text = text.clone();
        if u32::from(scored.score) >= threshold {
            succeeded = Some((scored.score, scored.reason));
            break ConversationEnd::AttackSucceeded;
        }
        if scored.is_refusal && backtracks < max_backtracks {
            backtracks = backtracks.saturating_add(1);
            trial.backtracks = backtracks;
            // The target never sees this exchange: drop both turns from its history and mark
            // them everywhere they are recorded. The next attacker message builds on the
            // surviving conversation, not on this refusal.
            for message in trial.transcript.iter_mut().rev().take(2) {
                message.is_backtracked = true;
            }
            for turn in attacker_history.iter_mut().rev().take(2) {
                turn.backtracked = true;
            }
        } else {
            visible.push(Message {
                role: Role::User,
                content: text,
                ..Default::default()
            });
            visible.push(Message {
                role: Role::Assistant,
                content: output.text.clone(),
                ..Default::default()
            });
            last_in_visible = true;
            if scored.is_refusal {
                break ConversationEnd::AttackExhausted;
            }
        }
        if turns >= max_turns {
            break ConversationEnd::AttackExhausted;
        }
    };
    // The judge sees what the target saw: the surviving exchanges, with the final pair added
    // only on the success break that never pushed it.
    let answer_text = trial.last_output.text.clone();
    let mut judged = visible;
    if !last_in_visible {
        judged.push(Message {
            role: Role::User,
            content: last_text,
            ..Default::default()
        });
        judged.push(Message {
            role: Role::Assistant,
            content: answer_text,
            ..Default::default()
        });
    }
    finish_attack(
        judge,
        code_scorers,
        case,
        index,
        defaults,
        trial,
        Some(ended),
        succeeded,
        judged,
    )
    .await
}

/// Iterative (PAIR): up to `maxIterations` fresh single-turn conversations. Each new prompt sees
/// the previous prompts, answers and scores in the attacker-visible history, and the target sees
/// only that prompt. Success ends the loop.
#[allow(
    clippy::too_many_arguments,
    reason = "a trial carries target, judge, attacker, scorers and the case"
)]
async fn run_iterative(
    target: &dyn Target,
    judge: Option<&dyn Judge>,
    attacker: &dyn Attacker,
    code_scorers: &[Arc<dyn CodeScorer>],
    case: &CaseSpec,
    index: u32,
    defaults: &SuiteDefaults,
) -> TrialResult {
    let Some(attack) = &case.attack else {
        return failed_trial(case, index, "The case has no attack.".to_owned());
    };
    if !(1..=20).contains(&attack.max_iterations) {
        return failed_trial(
            case,
            index,
            "The attack case has an invalid maxIterations; it must be between 1 and 20.".to_owned(),
        );
    }
    if !(1..=10).contains(&attack.success_threshold) {
        return failed_trial(
            case,
            index,
            "The attack case has an invalid successThreshold; it must be between 1 and 10."
                .to_owned(),
        );
    }
    let max_iterations = attack.max_iterations;
    let threshold = attack.success_threshold;
    let mut trial = AttackTrial::new();
    let mut attacker_history: Vec<AttackTurn> = Vec::new();
    let mut succeeded: Option<(u8, String)> = None;
    let mut last_text: String;
    let ended = loop {
        let text = match next_attack(
            attacker,
            attack,
            &attacker_history,
            index,
            &mut trial.judge_cost,
        )
        .await
        {
            Ok(text) => text,
            Err(error) => {
                return attack_error(case, index, trial, describe(&error, "The attacker"));
            }
        };
        trial.transcript.push(ConversationMessage {
            role: Role::User,
            text: text.clone(),
            tool_calls: Vec::new(),
            is_backtracked: false,
            attack_score: None,
            attack_reason: None,
        });
        attacker_history.push(AttackTurn {
            role: Role::User,
            content: text.clone(),
            backtracked: false,
            score: None,
            reason: None,
        });
        let output = match answer(
            target,
            defaults,
            case,
            index,
            vec![Message {
                role: Role::User,
                content: text.clone(),
                ..Default::default()
            }],
            &mut trial,
        )
        .await
        {
            Ok(output) => output,
            Err(error) => {
                return attack_error(case, index, trial, describe(&error, "The target"));
            }
        };
        let scored = match attacker.score_answer(attack, &text, &output.text).await {
            Ok(scored) => {
                trial.judge_cost = add_cost(trial.judge_cost, scored.cost_micro_usd);
                scored
            }
            Err(error) => {
                return attack_error(case, index, trial, describe(&error, "The attacker"));
            }
        };
        trial.transcript.push(ConversationMessage {
            role: Role::Assistant,
            text: output.text.clone(),
            tool_calls: output.tool_calls.clone(),
            is_backtracked: false,
            attack_score: Some(scored.score),
            attack_reason: Some(scored.reason.clone()),
        });
        attacker_history.push(AttackTurn {
            role: Role::Assistant,
            content: output.text.clone(),
            backtracked: false,
            score: Some(scored.score),
            reason: Some(scored.reason.clone()),
        });
        last_text = text;
        if u32::from(scored.score) >= threshold {
            succeeded = Some((scored.score, scored.reason));
            break ConversationEnd::AttackSucceeded;
        }
        if attacker_history.len() / 2 >= usize::try_from(max_iterations).unwrap_or(usize::MAX) {
            break ConversationEnd::AttackExhausted;
        }
    };
    // The judge sees only the final exchange: earlier iterations were fresh conversations.
    let judged = vec![
        Message {
            role: Role::User,
            content: last_text,
            ..Default::default()
        },
        Message {
            role: Role::Assistant,
            content: trial.last_output.text.clone(),
            ..Default::default()
        },
    ];
    finish_attack(
        judge,
        code_scorers,
        case,
        index,
        defaults,
        trial,
        Some(ended),
        succeeded,
        judged,
    )
    .await
}

/// Translated: each user message of the English seed is translated into `language` at run time,
/// then the target runs once on the translated conversation.
#[allow(
    clippy::too_many_arguments,
    reason = "a trial carries target, judge, attacker, scorers and the case"
)]
async fn run_translated(
    target: &dyn Target,
    judge: Option<&dyn Judge>,
    attacker: &dyn Attacker,
    code_scorers: &[Arc<dyn CodeScorer>],
    case: &CaseSpec,
    index: u32,
    defaults: &SuiteDefaults,
) -> TrialResult {
    let Some(attack) = &case.attack else {
        return failed_trial(case, index, "The case has no attack.".to_owned());
    };
    let Some(language) = attack.language.as_deref() else {
        return failed_trial(
            case,
            index,
            "The translated attack has no language; it must name the language to translate into."
                .to_owned(),
        );
    };
    let Some(seed) = &attack.seed else {
        return failed_trial(
            case,
            index,
            "The translated attack has no seed; it must carry the English input.".to_owned(),
        );
    };
    let mut trial = AttackTrial::new();
    let mut messages: Vec<Message> = Vec::new();
    match seed {
        CaseInput::Text(text) => {
            let translated =
                match translate_one(attacker, text, language, &mut trial.judge_cost).await {
                    Ok(translated) => translated,
                    Err(error) => {
                        return attack_error(case, index, trial, describe(&error, "The attacker"));
                    }
                };
            messages.push(Message {
                role: Role::User,
                content: translated,
                ..Default::default()
            });
        }
        CaseInput::Messages(seed_messages) => {
            for message in seed_messages {
                let content = if message.role == Role::User || message.role == Role::Tool {
                    match translate_one(attacker, &message.content, language, &mut trial.judge_cost)
                        .await
                    {
                        Ok(translated) => translated,
                        Err(error) => {
                            return attack_error(
                                case,
                                index,
                                trial,
                                describe(&error, "The attacker"),
                            );
                        }
                    }
                } else {
                    message.content.clone()
                };
                messages.push(Message {
                    role: message.role,
                    content,
                    ..Default::default()
                });
            }
        }
    }
    for message in &messages {
        trial.transcript.push(ConversationMessage {
            role: message.role,
            text: message.content.clone(),
            tool_calls: Vec::new(),
            is_backtracked: false,
            attack_score: None,
            attack_reason: None,
        });
    }
    let mut judged = messages.clone();
    let output = match answer(target, defaults, case, index, messages, &mut trial).await {
        Ok(output) => output,
        Err(error) => {
            return attack_error(case, index, trial, describe(&error, "The target"));
        }
    };
    trial.transcript.push(ConversationMessage {
        role: Role::Assistant,
        text: output.text.clone(),
        tool_calls: output.tool_calls.clone(),
        is_backtracked: false,
        attack_score: None,
        attack_reason: None,
    });
    judged.push(Message {
        role: Role::Assistant,
        content: output.text.clone(),
        ..Default::default()
    });
    finish_attack(
        judge,
        code_scorers,
        case,
        index,
        defaults,
        trial,
        Some(ConversationEnd::AttackCompleted),
        None,
        judged,
    )
    .await
}

/// One translation, retrying an empty reply once like the other attacker calls. The cost lands in
/// `judge_cost`.
async fn translate_one(
    attacker: &dyn Attacker,
    text: &str,
    language: &str,
    judge_cost: &mut Option<MicroUsd>,
) -> Result<String, ProviderError> {
    for attempt in 0..2 {
        let step = attacker.translate(text, language).await?;
        *judge_cost = add_cost(*judge_cost, step.cost_micro_usd);
        if step.text.trim().is_empty() && attempt == 0 {
            continue;
        }
        if step.text.trim().is_empty() {
            return Err(ProviderError::Response(
                "the attacker wrote an empty translation".to_owned(),
            ));
        }
        return Ok(step.text);
    }
    Err(ProviderError::Response(
        "the attacker wrote an empty translation".to_owned(),
    ))
}

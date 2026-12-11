//! What a caller asks the runner to do, and what it would cost.
use std::collections::{BTreeMap, BTreeSet};

use hyperion_core::{Assertion, CaseSpec, MetricFamily, MicroUsd, SuiteSpec, TokenUsage};
use hyperion_providers::PriceTable;
use serde::{Deserialize, Serialize};

/// One run of one resolved suite. Inheritance is already applied by the caller, so the runner
/// never reads `extends`.
#[derive(Debug, Clone, PartialEq)]
pub struct RunPlan {
    pub suite: SuiteSpec,
    /// Keys the gate must not let disappear. The CLI derives it from `required` case policies.
    pub required_case_keys: BTreeSet<String>,
    /// Overrides `defaults.trials` for every case that does not set its own.
    pub trials: Option<u32>,
    /// Overrides `defaults.budgetMicroUsd`.
    pub budget_micro_usd: Option<i64>,
    /// Overrides `defaults.concurrency`.
    pub concurrency: Option<u32>,
}

/// Cost and size of a run before it starts, for a dry run or a budget check.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Estimate {
    pub cases: u32,
    pub trials: u32,
    pub estimated_cost_micro_usd: MicroUsd,
}

/// Tokens assumed for one model call when only a price is known: a generous prompt and a short
/// answer. The estimate is a ceiling for a budget check, not a prediction.
const ASSUMED_INPUT_TOKENS: u64 = 800;
const ASSUMED_OUTPUT_TOKENS: u64 = 300;

impl RunPlan {
    /// Trials for one case: the case's own override, then the plan's, then the suite default.
    #[must_use]
    pub fn trials_for(&self, case: &CaseSpec) -> u32 {
        case.trials
            .or(self.trials)
            .unwrap_or(self.suite.defaults.trials)
            .clamp(1, 100)
    }

    /// Total trials across every case.
    #[must_use]
    pub fn total_trials(&self) -> u32 {
        let total: u32 = self
            .suite
            .cases
            .iter()
            .map(|case| self.trials_for(case))
            .fold(0, u32::saturating_add);
        total
    }

    /// Concurrent target calls, never zero: a zero semaphore would deadlock the run.
    #[must_use]
    pub fn concurrency(&self) -> u32 {
        self.concurrency
            .unwrap_or(self.suite.defaults.concurrency)
            .clamp(1, 64)
    }

    /// The run's hard budget, in micro-USD, when it has one.
    #[must_use]
    pub fn budget(&self) -> Option<i64> {
        self.budget_micro_usd
            .or(self.suite.defaults.budget_micro_usd)
    }

    /// Every assertion a case runs, defaults first.
    pub fn assertions_for<'a>(&'a self, case: &'a CaseSpec) -> impl Iterator<Item = &'a Assertion> {
        self.suite.defaults.assert.iter().chain(case.assert.iter())
    }

    /// Variables a target sees: the suite's, overlaid by the case's.
    #[must_use]
    pub fn vars_for(&self, case: &CaseSpec) -> BTreeMap<String, serde_json::Value> {
        let mut vars = self.suite.defaults.vars.clone();
        for (name, value) in &case.vars {
            vars.insert(name.clone(), value.clone());
        }
        vars
    }
}

/// Cases x trials x (one target call plus one judge call per judge assertion), at the model's
/// price. `model` is the target's model; a judge on another model is priced at the same rate,
/// which over- or under-states the estimate but never hides a missing price.
#[must_use]
pub fn estimate(plan: &RunPlan, prices: &PriceTable, model: Option<&str>) -> Estimate {
    let cases = u32::try_from(plan.suite.cases.len()).unwrap_or(u32::MAX);
    let mut trials = 0u32;
    let mut cost = MicroUsd(0);
    for case in &plan.suite.cases {
        let count = plan.trials_for(case);
        trials = trials.saturating_add(count);
        let judge_calls: i64 = i64::try_from(
            plan.assertions_for(case)
                .filter(|assertion| assertion.kind.family() == MetricFamily::Judge)
                .count(),
        )
        .unwrap_or(i64::MAX);
        let Some(model) = model else { continue };
        // An unpriced model cannot be estimated: it adds nothing, and the run still starts; the
        // actual cost comes back as unknown once the call is made.
        let per_call = prices
            .cost(
                model,
                TokenUsage {
                    input: ASSUMED_INPUT_TOKENS,
                    output: ASSUMED_OUTPUT_TOKENS,
                },
            )
            .map_or(0, |cost| cost.0);
        // A simulated trial may call the target up to `maxTurns` times and the simulator one
        // more time than that (every answer with a follow-up, one per turn boundary); price both
        // at the judge rate, like the caps the budget enforces. An attacked trial calls, per
        // turn, one target, one attacker and one scorer call, plus one attacker and one scorer
        // call per backtrack; a translated trial translates every user message of the seed
        // and runs the target once.
        let calls = if let Some(simulate) = &case.simulate {
            let turns = i64::from(simulate.max_turns.clamp(1, 20));
            turns
                .saturating_add(turns.saturating_add(1))
                .saturating_add(judge_calls)
        } else if let Some(attack) = &case.attack {
            match attack.strategy {
                hyperion_core::AttackStrategy::Crescendo => {
                    let turns = i64::from(attack.max_turns.clamp(1, 20));
                    let backtracks = i64::from(attack.max_backtracks.clamp(0, 10));
                    turns
                        .saturating_mul(3)
                        .saturating_add(backtracks.saturating_mul(2))
                        .saturating_add(judge_calls)
                }
                hyperion_core::AttackStrategy::Iterative => {
                    let iterations = i64::from(attack.max_iterations.clamp(1, 20));
                    iterations.saturating_mul(3).saturating_add(judge_calls)
                }
                hyperion_core::AttackStrategy::Translated => match &attack.seed {
                    Some(hyperion_core::CaseInput::Messages(messages)) => i64::try_from(
                        messages
                            .iter()
                            .filter(|message| {
                                message.role == hyperion_core::Role::User
                                    || message.role == hyperion_core::Role::Tool
                            })
                            .count(),
                    )
                    .unwrap_or(0)
                    .saturating_add(1)
                    .saturating_add(judge_calls),
                    _ => 2_i64.saturating_add(judge_calls),
                },
            }
        } else {
            judge_calls.saturating_add(1)
        };
        let per_trial = per_call.saturating_mul(calls);
        cost = cost.saturating_add(MicroUsd(per_trial.saturating_mul(i64::from(count))));
    }
    Estimate {
        cases,
        trials,
        estimated_cost_micro_usd: cost,
    }
}

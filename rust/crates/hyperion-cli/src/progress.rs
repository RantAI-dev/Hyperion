//! Progress on stderr: one line per finished case, coloured only on a terminal without NO_COLOR.
use std::collections::BTreeMap;
use std::io::IsTerminal;
use std::sync::Mutex;

use hyperion_core::{TrialResult, trial_passed, wilson_interval};
use hyperion_eval::{EvalError, RunObserver};

#[derive(Debug, Clone, Copy, Default)]
struct CaseProgress {
    trials: u32,
    passed: u32,
}

/// Prints a case's verdict once its last trial finishes, so a run of 20 trials does not scroll
/// past 20 lines.
pub struct Progress {
    expected: BTreeMap<String, u32>,
    state: Mutex<BTreeMap<String, CaseProgress>>,
    use_color: bool,
}

impl Progress {
    #[must_use]
    pub fn new(expected: BTreeMap<String, u32>) -> Self {
        let use_color = std::io::stderr().is_terminal() && std::env::var_os("NO_COLOR").is_none();
        Self {
            expected,
            state: Mutex::new(BTreeMap::new()),
            use_color,
        }
    }

    /// Counts the trial and returns `(case key, passed, trials)` when the case is now complete.
    fn record(&self, trial: &TrialResult) -> Option<(String, u32, u32)> {
        let Ok(mut state) = self.state.lock() else {
            return None;
        };
        let entry = state.entry(trial.case_key.clone()).or_default();
        entry.trials = entry.trials.saturating_add(1);
        if trial_passed(&trial.scores, trial.error.as_deref()) {
            entry.passed = entry.passed.saturating_add(1);
        }
        let expected = self
            .expected
            .get(&trial.case_key)
            .copied()
            .unwrap_or(entry.trials);
        (entry.trials >= expected).then(|| (trial.case_key.clone(), entry.passed, entry.trials))
    }

    fn print_line(&self, key: &str, passed: u32, trials: u32) {
        let (low, high) = wilson_interval(passed, trials);
        let rate = if trials == 0 {
            0.0
        } else {
            f64::from(passed) / f64::from(trials)
        };
        let ok = passed == trials;
        let mark = if ok { '✔' } else { '✘' };
        let line = format!(
            "{mark} {key:<28} {:>4.0}%  [{:.0}%–{:.0}%]",
            rate * 100.0,
            low * 100.0,
            high * 100.0
        );
        if self.use_color {
            let color = if ok { "\u{1b}[32m" } else { "\u{1b}[31m" };
            eprintln!("{color}{line}\u{1b}[0m");
        } else {
            eprintln!("{line}");
        }
    }
}

#[async_trait::async_trait]
impl RunObserver for Progress {
    async fn trial_finished(
        &self,
        trial: &TrialResult,
        _done: u32,
        _total: u32,
    ) -> Result<(), EvalError> {
        if let Some((key, passed, trials)) = self.record(trial) {
            self.print_line(&key, passed, trials);
        }
        Ok(())
    }
}

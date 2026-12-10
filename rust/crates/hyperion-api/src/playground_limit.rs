//! The playground's run budget: 60 calls per project per minute, kept in memory for this process.
//! A playground call spends the project's secrets and upstream money, so one project cannot loop on
//! it; a restart forgets the counts, like the login throttle.

use std::collections::HashMap;
use std::collections::VecDeque;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use uuid::Uuid;

/// The most calls one project may make inside [`WINDOW`].
pub const MAX_RUNS: usize = 60;
/// How far back calls are counted.
pub const WINDOW: Duration = Duration::from_secs(60);

/// Per-project call times inside the current window.
#[derive(Debug)]
pub struct PlaygroundLimiter {
    calls: Mutex<HashMap<Uuid, VecDeque<Instant>>>,
}

impl Default for PlaygroundLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl PlaygroundLimiter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            calls: Mutex::new(HashMap::new()),
        }
    }

    /// Records a call for `project`, or returns the seconds to wait when the project is over its
    /// budget. The refused call is not recorded, so waiting the returned time is enough.
    ///
    /// # Errors
    /// `Retry-After` seconds, at least one, when the project already made [`MAX_RUNS`] calls.
    pub fn check(&self, project: Uuid) -> Result<(), u64> {
        let now = Instant::now();
        let mut calls = self.lock();
        let recent = calls.entry(project).or_default();
        while recent
            .front()
            .is_some_and(|at| now.duration_since(*at) >= WINDOW)
        {
            recent.pop_front();
        }
        if recent.len() >= MAX_RUNS {
            let oldest = recent.front().copied().unwrap_or(now);
            let wait = WINDOW.saturating_sub(now.duration_since(oldest));
            return Err(wait.as_secs().max(1));
        }
        recent.push_back(now);
        Ok(())
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Uuid, VecDeque<Instant>>> {
        // A panic while holding the lock leaves the counts readable; they are only a throttle.
        self.calls
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "tests")]
    use super::*;

    #[test]
    fn the_sixty_first_call_in_a_minute_is_refused() {
        let limiter = PlaygroundLimiter::new();
        let project = Uuid::now_v7();
        for _ in 0..MAX_RUNS {
            assert!(limiter.check(project).is_ok());
        }
        assert!(limiter.check(project).is_err());
        // Another project has its own budget.
        assert!(limiter.check(Uuid::now_v7()).is_ok());
    }
}

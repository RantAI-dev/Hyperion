//! Login throttling: 10 failures per email per 15 minutes, kept in memory for this process. One
//! server process is the common deployment; a restart forgets the failures.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The most failures allowed inside [`WINDOW`].
pub const MAX_FAILURES: usize = 10;
/// How far back failures are counted.
pub const WINDOW: Duration = Duration::from_secs(15 * 60);

/// Per-email failure counts.
#[derive(Debug)]
pub struct LoginLimiter {
    failures: Mutex<HashMap<String, Vec<Instant>>>,
}

impl Default for LoginLimiter {
    fn default() -> Self {
        Self::new()
    }
}

impl LoginLimiter {
    #[must_use]
    pub fn new() -> Self {
        Self {
            failures: Mutex::new(HashMap::new()),
        }
    }

    /// Seconds until this email may try again, or `None` when it may try now.
    #[must_use]
    pub fn blocked_for(&self, email: &str) -> Option<u64> {
        let key = email.to_lowercase();
        let now = Instant::now();
        let mut failures = self.lock();
        let recent = failures.get_mut(&key)?;
        recent.retain(|at| now.duration_since(*at) < WINDOW);
        if recent.len() < MAX_FAILURES {
            return None;
        }
        let oldest = recent.first()?;
        let elapsed = now.duration_since(*oldest);
        Some(WINDOW.saturating_sub(elapsed).as_secs().max(1))
    }

    /// Records one failed attempt, dropping anything older than the window.
    pub fn record_failure(&self, email: &str) {
        let key = email.to_lowercase();
        let now = Instant::now();
        let mut failures = self.lock();
        let recent = failures.entry(key).or_default();
        recent.retain(|at| now.duration_since(*at) < WINDOW);
        recent.push(now);
    }

    /// Forgets the failures for an email after a successful sign-in.
    pub fn clear(&self, email: &str) {
        self.lock().remove(&email.to_lowercase());
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<Instant>>> {
        // A panic while holding the lock leaves the counts readable; they are only a throttle.
        self.failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_eleventh_failure_blocks_and_a_success_clears() {
        let limiter = LoginLimiter::new();
        for _ in 0..MAX_FAILURES {
            assert!(limiter.blocked_for("a@example.com").is_none());
            limiter.record_failure("A@Example.com");
        }
        assert!(limiter.blocked_for("a@example.com").is_some());
        limiter.clear("a@example.com");
        assert!(limiter.blocked_for("a@example.com").is_none());
    }
}

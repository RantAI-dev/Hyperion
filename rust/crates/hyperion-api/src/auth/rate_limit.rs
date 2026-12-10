//! Login throttling, kept in memory for this process. Two counters bound a guessing campaign:
//! 10 failures per email and 50 per client address, each per 15 minutes. The address counter is
//! what stops one client from spreading guesses over many email names. A restart forgets both.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// The most failures allowed for one email inside [`WINDOW`].
pub const MAX_FAILURES: usize = 10;
/// The most failures allowed from one client address inside [`WINDOW`].
pub const MAX_CLIENT_FAILURES: usize = 50;
/// How far back failures are counted.
pub const WINDOW: Duration = Duration::from_secs(15 * 60);

/// Failure counts, keyed by `email:<lower case>` or `ip:<address>`.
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
        self.blocked_for_key(&email_key(email), MAX_FAILURES)
    }

    /// Records one failed attempt for an email, dropping anything older than the window.
    pub fn record_failure(&self, email: &str) {
        self.record_key(&email_key(email));
    }

    /// Forgets the failures for an email after a successful sign-in. The address counter is not
    /// cleared: a successful guess must not reopen the campaign for every other email.
    pub fn clear(&self, email: &str) {
        self.lock().remove(&email_key(email));
    }

    /// Seconds until this client address may try again, or `None` when it may try now.
    #[must_use]
    pub fn blocked_for_client(&self, client: &str) -> Option<u64> {
        self.blocked_for_key(&ip_key(client), MAX_CLIENT_FAILURES)
    }

    /// Records one failed attempt for a client address.
    pub fn record_client_failure(&self, client: &str) {
        self.record_key(&ip_key(client));
    }

    fn blocked_for_key(&self, key: &str, max: usize) -> Option<u64> {
        let now = Instant::now();
        let mut failures = self.lock();
        let recent = failures.get_mut(key)?;
        recent.retain(|at| now.duration_since(*at) < WINDOW);
        if recent.len() < max {
            return None;
        }
        let oldest = recent.first()?;
        let elapsed = now.duration_since(*oldest);
        Some(WINDOW.saturating_sub(elapsed).as_secs().max(1))
    }

    fn record_key(&self, key: &str) {
        let now = Instant::now();
        let mut failures = self.lock();
        let recent = failures.entry(key.to_owned()).or_default();
        recent.retain(|at| now.duration_since(*at) < WINDOW);
        recent.push(now);
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<String, Vec<Instant>>> {
        // A panic while holding the lock leaves the counts readable; they are only a throttle.
        self.failures
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
    }
}

fn email_key(email: &str) -> String {
    format!("email:{}", email.to_lowercase())
}

fn ip_key(client: &str) -> String {
    format!("ip:{client}")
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

    #[test]
    fn one_client_is_bounded_across_many_emails() {
        let limiter = LoginLimiter::new();
        for attempt in 0..MAX_CLIENT_FAILURES {
            assert!(limiter.blocked_for_client("203.0.113.7").is_none());
            limiter.record_client_failure("203.0.113.7");
            assert!(
                limiter
                    .blocked_for(&format!("guess-{attempt}@example.com"))
                    .is_none()
            );
        }
        assert!(limiter.blocked_for_client("203.0.113.7").is_some());
        assert!(limiter.blocked_for_client("203.0.113.8").is_none());
    }
}

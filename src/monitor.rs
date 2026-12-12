//! The monitor loop: check the target over Tor, report on success, and count
//! consecutive failures. The decision logic lives here so it can be tested
//! without a network; `main.rs` wires it to real Tor and reporting.

use crate::config::Config;

/// The result of one check, independent of how it was performed.
#[derive(Debug, PartialEq, Eq)]
pub enum CheckResult {
    /// The fetch completed and the required content (if any) was present.
    Ok,
    /// The fetch failed or the content was missing.
    Fail(String),
}

/// Decide whether a fetched body satisfies the configured check.
pub fn evaluate(body: &str, contents: Option<&str>) -> CheckResult {
    match contents {
        Some(needle) if !body.contains(needle) => {
            CheckResult::Fail(format!("couldn't find {needle:?} in response"))
        }
        _ => CheckResult::Ok,
    }
}

/// Tracks consecutive failures across checks.
#[derive(Debug)]
pub struct FailureCounter {
    consecutive: u32,
    limit: u32,
}

impl FailureCounter {
    /// Create a counter that trips after `limit` consecutive failures.
    pub fn new(limit: u32) -> Self {
        Self {
            consecutive: 0,
            limit,
        }
    }

    /// Record a success, resetting the streak.
    pub fn record_success(&mut self) {
        self.consecutive = 0;
    }

    /// Record a failure and return the new streak length.
    pub fn record_failure(&mut self) -> u32 {
        self.consecutive += 1;
        self.consecutive
    }

    /// True once the failure streak reaches the configured limit.
    pub fn should_restart(&self) -> bool {
        self.consecutive >= self.limit
    }

    /// Current streak length.
    pub fn consecutive(&self) -> u32 {
        self.consecutive
    }
}

/// Whether the short self-test should stop after this iteration.
///
/// Only applies when `TEST_CI` is set. Mirrors the Python behaviour: run a
/// handful of checks, then exit 0 if there were no failures at that point and
/// 1 otherwise.
pub fn short_test_done(test_ci: bool, iterations: u32, failures: u32) -> Option<i32> {
    if test_ci && iterations >= SHORT_TEST_ITERATIONS {
        Some(if failures == 0 { 0 } else { 1 })
    } else {
        None
    }
}

/// Number of check iterations the `TEST_CI` short test performs.
pub const SHORT_TEST_ITERATIONS: u32 = 3;

/// Print a failure result in the same shape as the Python monitor.
pub fn log_check_failure(cfg: &Config, reason: &str) {
    println!("FAIL: {reason} on {}", cfg.monitor_url);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluate_without_contents_accepts_anything() {
        assert_eq!(evaluate("", None), CheckResult::Ok);
        assert_eq!(evaluate("error page", None), CheckResult::Ok);
    }

    #[test]
    fn evaluate_requires_substring() {
        assert_eq!(evaluate("hello world", Some("world")), CheckResult::Ok);
        assert!(matches!(
            evaluate("hello", Some("world")),
            CheckResult::Fail(_)
        ));
    }

    #[test]
    fn counter_resets_on_success() {
        let mut c = FailureCounter::new(3);
        c.record_failure();
        c.record_failure();
        assert_eq!(c.consecutive(), 2);
        c.record_success();
        assert_eq!(c.consecutive(), 0);
        assert!(!c.should_restart());
    }

    #[test]
    fn counter_trips_at_limit() {
        let mut c = FailureCounter::new(2);
        assert_eq!(c.record_failure(), 1);
        assert!(!c.should_restart());
        assert_eq!(c.record_failure(), 2);
        assert!(c.should_restart());
    }

    #[test]
    fn short_test_stops_and_reports() {
        assert_eq!(short_test_done(true, 1, 0), None);
        assert_eq!(short_test_done(true, SHORT_TEST_ITERATIONS, 0), Some(0));
        assert_eq!(short_test_done(true, SHORT_TEST_ITERATIONS, 2), Some(1));
    }

    #[test]
    fn short_test_ignored_without_test_ci() {
        assert_eq!(short_test_done(false, 100, 0), None);
    }
}

//! Environment-based configuration, mirroring the original Python monitor's
//! variable names and defaults so existing deployments keep working.

use std::env;
use std::time::Duration;

/// Default target URL used by the opt-in `TEST_CI` short test. This is the
/// maintainer's own onion site, matching the original script.
pub const TEST_CI_TOR_URL: &str =
    "http://tweedge32j4ib2hrj57l676twj2rwedkkkbr57xcz5z73vpkolws6vid.onion/";
/// Default report URL used by the `TEST_CI` short test.
pub const TEST_CI_REPORT_URL: &str = "https://chris.partridge.tech/";

/// Everything the monitor needs to run, resolved from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// The `.onion` (or clearnet) URL to check over Tor.
    pub monitor_url: String,
    /// The clearnet URL to hit when the check succeeds.
    pub report_url: String,
    /// Optional substring that must appear in the fetched body.
    pub contents: Option<String>,
    /// Per-request timeout while fetching over Tor.
    pub timeout: Duration,
    /// Whether to print only bootstrap progress or all Tor log lines.
    pub tor_messages: TorMessages,
    /// Seconds to sleep between checks.
    pub sleep: u64,
    /// Consecutive failures tolerated before exiting non-zero.
    pub restart_after_failures: u32,
    /// Report response codes below this are considered healthy.
    pub report_code_under: u16,
    /// When set, run the short self-test and exit.
    pub test_ci: bool,
}

/// How much Tor logging to surface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TorMessages {
    /// Only print bootstrap progress (the default).
    BootstrapOnly,
    /// Print all Tor messages Arti exposes.
    All,
}

/// Why configuration loading failed.
#[derive(Debug, PartialEq, Eq)]
pub struct ConfigError(pub String);

impl std::fmt::Display for ConfigError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl std::error::Error for ConfigError {}

/// Read configuration from the process environment.
pub fn from_env() -> Result<Config, ConfigError> {
    from_source(|key| env::var(key).ok())
}

/// Read configuration from an arbitrary key/value source (testable).
pub fn from_source(get: impl Fn(&str) -> Option<String>) -> Result<Config, ConfigError> {
    let test_ci = get("TEST_CI").map(|v| is_truthy(&v)).unwrap_or(false);

    let (monitor_url, report_url) = if test_ci {
        (TEST_CI_TOR_URL.to_string(), TEST_CI_REPORT_URL.to_string())
    } else {
        let monitor_url = get("MONITOR_TOR_URL").filter(|v| !v.is_empty());
        let report_url = get("UPTIME_REPORT_URL").filter(|v| !v.is_empty());
        match (monitor_url, report_url) {
            (Some(m), Some(r)) => (m, r),
            _ => {
                return Err(ConfigError(
                    "Missing required environment variables MONITOR_TOR_URL and UPTIME_REPORT_URL - see README.md"
                        .to_string(),
                ))
            }
        }
    };

    let contents = get("MONITOR_TOR_CONTENTS").filter(|v| !v.is_empty());

    let timeout = parse_or(get("MONITOR_TOR_TIMEOUT"), 30, "MONITOR_TOR_TIMEOUT")?;
    let sleep = parse_or(get("MONITOR_SLEEP"), 30, "MONITOR_SLEEP")?;
    let restart_after_failures = parse_or(
        get("RESTART_AFTER_X_FAILURES"),
        10,
        "RESTART_AFTER_X_FAILURES",
    )?;
    let report_code_under = parse_or(
        get("UPTIME_REPORT_RESPONSE_CODE_UNDER"),
        300,
        "UPTIME_REPORT_RESPONSE_CODE_UNDER",
    )?;

    let tor_messages = match get("PRINT_TOR_MESSAGES").as_deref() {
        None | Some("bootstrap_only") | Some("") => TorMessages::BootstrapOnly,
        Some(_) => TorMessages::All,
    };

    Ok(Config {
        monitor_url,
        report_url,
        contents,
        timeout: Duration::from_secs(timeout),
        tor_messages,
        sleep,
        restart_after_failures,
        report_code_under,
        test_ci,
    })
}

/// Parse an integer, falling back to `default` when unset/empty.
fn parse_or<T>(raw: Option<String>, default: T, name: &str) -> Result<T, ConfigError>
where
    T: std::str::FromStr,
{
    match raw {
        None => Ok(default),
        Some(v) if v.is_empty() => Ok(default),
        Some(v) => v.parse().map_err(|_| {
            ConfigError(format!(
                "Invalid value for {name}: {v:?} (expected a number)"
            ))
        }),
    }
}

/// Interpret common truthy strings, matching Python's `getenv_or_default`.
fn is_truthy(value: &str) -> bool {
    matches!(
        value.trim().to_ascii_lowercase().as_str(),
        "1" | "on" | "true" | "yes" | "y"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn cfg(pairs: &[(&str, &str)]) -> Result<Config, ConfigError> {
        let map: HashMap<String, String> = pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect();
        from_source(|k| map.get(k).cloned())
    }

    #[test]
    fn requires_urls() {
        let err = cfg(&[]).unwrap_err();
        assert!(err.0.contains("MONITOR_TOR_URL"));
    }

    #[test]
    fn empty_urls_count_as_missing() {
        assert!(cfg(&[("MONITOR_TOR_URL", ""), ("UPTIME_REPORT_URL", "x")]).is_err());
    }

    #[test]
    fn defaults_match_python() {
        let c = cfg(&[
            ("MONITOR_TOR_URL", "http://x.onion/"),
            ("UPTIME_REPORT_URL", "https://y"),
        ])
        .unwrap();
        assert_eq!(c.timeout, Duration::from_secs(30));
        assert_eq!(c.sleep, 30);
        assert_eq!(c.restart_after_failures, 10);
        assert_eq!(c.report_code_under, 300);
        assert_eq!(c.tor_messages, TorMessages::BootstrapOnly);
        assert!(c.contents.is_none());
        assert!(!c.test_ci);
    }

    #[test]
    fn parses_overrides() {
        let c = cfg(&[
            ("MONITOR_TOR_URL", "http://x.onion/"),
            ("UPTIME_REPORT_URL", "https://y"),
            ("MONITOR_TOR_CONTENTS", "hello"),
            ("MONITOR_TOR_TIMEOUT", "5"),
            ("MONITOR_SLEEP", "10"),
            ("RESTART_AFTER_X_FAILURES", "3"),
            ("UPTIME_REPORT_RESPONSE_CODE_UNDER", "200"),
            ("PRINT_TOR_MESSAGES", "all"),
        ])
        .unwrap();
        assert_eq!(c.contents.as_deref(), Some("hello"));
        assert_eq!(c.timeout, Duration::from_secs(5));
        assert_eq!(c.sleep, 10);
        assert_eq!(c.restart_after_failures, 3);
        assert_eq!(c.report_code_under, 200);
        assert_eq!(c.tor_messages, TorMessages::All);
    }

    #[test]
    fn rejects_bad_numbers() {
        let err = cfg(&[
            ("MONITOR_TOR_URL", "http://x.onion/"),
            ("UPTIME_REPORT_URL", "https://y"),
            ("MONITOR_SLEEP", "soon"),
        ])
        .unwrap_err();
        assert!(err.0.contains("MONITOR_SLEEP"));
    }

    #[test]
    fn test_ci_overrides_urls() {
        let c = cfg(&[("TEST_CI", "ON")]).unwrap();
        assert!(c.test_ci);
        assert_eq!(c.monitor_url, TEST_CI_TOR_URL);
        assert_eq!(c.report_url, TEST_CI_REPORT_URL);
    }

    #[test]
    fn test_ci_off_is_false() {
        let c = cfg(&[
            ("TEST_CI", "0"),
            ("MONITOR_TOR_URL", "http://x.onion/"),
            ("UPTIME_REPORT_URL", "https://y"),
        ])
        .unwrap();
        assert!(!c.test_ci);
    }
}

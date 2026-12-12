//! Reporting success to a clearnet uptime monitor.
//!
//! This deliberately does **not** go through Tor: the report endpoint is a
//! normal clearnet URL, and we want its availability to be independent of the
//! circuit we just used.

use std::time::Duration;

/// The outcome of one report attempt, for logging and testing.
#[derive(Debug, PartialEq, Eq)]
pub enum ReportOutcome {
    /// Reported and the status code was below the threshold.
    Ok(u16),
    /// Reported, but the status code was at or above the threshold.
    UnexpectedCode(u16),
    /// The request itself failed.
    Failed(String),
}

/// Send a report request and classify the result. A failed report is logged,
/// not fatal, matching the old behaviour.
pub fn report(url: &str, code_under: u16) -> ReportOutcome {
    let agent = ureq::Agent::config_builder()
        // Match the old httpx default (5s), independent of the Tor timeout.
        .timeout_global(Some(Duration::from_secs(5)))
        // Do not follow redirects (httpx did not either); any status is
        // reported back for classification.
        .max_redirects(0)
        .http_status_as_error(false)
        .user_agent(concat!("tor-uptime-monitor/", env!("CARGO_PKG_VERSION")))
        // Built with native-tls only; ureq otherwise defaults to rustls.
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .provider(ureq::tls::TlsProvider::NativeTls)
                .build(),
        )
        .build()
        .new_agent();

    match agent.get(url).call() {
        Ok(response) => classify_status(response.status().as_u16(), code_under),
        Err(e) => ReportOutcome::Failed(e.to_string()),
    }
}

/// Decide whether a report response code is acceptable.
fn classify_status(code: u16, code_under: u16) -> ReportOutcome {
    if code < code_under {
        ReportOutcome::Ok(code)
    } else {
        ReportOutcome::UnexpectedCode(code)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ok_when_under_threshold() {
        assert_eq!(classify_status(200, 300), ReportOutcome::Ok(200));
    }

    #[test]
    fn unexpected_when_at_or_over_threshold() {
        assert_eq!(
            classify_status(300, 300),
            ReportOutcome::UnexpectedCode(300)
        );
        assert_eq!(
            classify_status(500, 300),
            ReportOutcome::UnexpectedCode(500)
        );
    }
}

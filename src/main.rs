//! tor-uptime-monitor: periodically check a Tor (`.onion`) site over embedded
//! Arti, and report success to a clearnet uptime monitor.

use std::process::ExitCode;
use std::thread::sleep;
use std::time::{Duration, Instant};

use tor_uptime_monitor::config::{self, Config, TorMessages};
use tor_uptime_monitor::monitor::{
    evaluate, log_check_failure, short_test_done, CheckResult, FailureCounter,
};
use tor_uptime_monitor::report::{report, ReportOutcome};
use tor_uptime_monitor::tor::{Client, FetchError, Tor};

fn main() -> ExitCode {
    let cfg = match config::from_env() {
        Ok(cfg) => cfg,
        Err(e) => {
            println!("MONITOR: {e}");
            return ExitCode::FAILURE;
        }
    };

    println!("MONITOR: Starting up Tor and preparing to monitor");

    let state_dir = std::env::var("STATE_DIR").unwrap_or_else(|_| "/data/state".to_string());
    let cache_dir = std::env::var("CACHE_DIR").unwrap_or_else(|_| "/data/cache".to_string());
    let print_bootstrap = matches!(
        cfg.tor_messages,
        TorMessages::BootstrapOnly | TorMessages::All
    );

    let tor = match Tor::new(
        std::path::Path::new(&state_dir),
        std::path::Path::new(&cache_dir),
        cfg.timeout,
        print_bootstrap,
    ) {
        Ok(tor) => tor,
        Err(e) => {
            println!("MONITOR: Failed to start Tor: {e}");
            return ExitCode::FAILURE;
        }
    };

    run(&cfg, tor)
}

fn run(cfg: &Config, tor: Tor) -> ExitCode {
    let mut failures = FailureCounter::new(cfg.restart_after_failures);
    // Once a failure rotates us to an isolated client, keep using it so its
    // circuits get reused (and rotated again on the next failure).
    let mut client: Option<Client> = None;
    let mut iterations: u32 = 0;

    loop {
        sleep(Duration::from_secs(cfg.sleep));
        iterations += 1;

        let result = check(cfg, &tor, client.clone());
        match result {
            CheckResult::Ok => {
                failures.record_success();
                report_success(cfg);
            }
            CheckResult::Fail(reason) => {
                log_check_failure(cfg, &reason);
                failures.record_failure();
                // Force fresh circuits for the next attempt (best-effort NEWNYM).
                client = Some(tor.isolated());
            }
        }

        if let Some(code) = short_test_done(cfg.test_ci, iterations, failures.consecutive()) {
            if code == 0 {
                println!("SHORT TEST: Completed with no failures!");
            } else {
                println!("SHORT TEST: FAILED! Check preceding logs.");
            }
            return if code == 0 {
                ExitCode::SUCCESS
            } else {
                ExitCode::FAILURE
            };
        }

        if failures.should_restart() {
            println!("MONITOR: Restarting because we've failed too many times in a row");
            return ExitCode::FAILURE;
        }
    }
}

/// Run one check over Tor, reusing the base client unless a rotation is pending.
fn check(cfg: &Config, tor: &Tor, rotated: Option<Client>) -> CheckResult {
    let start = Instant::now();
    let fetched = match rotated {
        Some(client) => tor.fetch_with(client, &cfg.monitor_url),
        None => tor.fetch(&cfg.monitor_url),
    };

    match fetched {
        Ok(body) => match evaluate(&body, cfg.contents.as_deref()) {
            CheckResult::Ok => {
                let elapsed = start.elapsed().as_secs_f64();
                println!("OK: Fetched and validated the target URL in {elapsed:.3}s");
                CheckResult::Ok
            }
            fail => fail,
        },
        Err(FetchError::Timeout) => {
            CheckResult::Fail(format!("Fetch timed out after {}s", cfg.timeout.as_secs()))
        }
        Err(FetchError::Failed(msg)) => CheckResult::Fail(format!("Fetch failed: {msg}")),
    }
}

/// Report success, logging the outcome.
fn report_success(cfg: &Config) {
    match report(&cfg.report_url, cfg.report_code_under, cfg.timeout) {
        ReportOutcome::Ok(code) => {
            println!("OK: Reported success to uptime monitor (response code: {code})")
        }
        ReportOutcome::UnexpectedCode(code) => println!(
            "WARN: Unexpected response code ({code}) from {}",
            cfg.report_url
        ),
        ReportOutcome::Failed(msg) => println!(
            "WARN: Exception {msg} occurred when accessing uptime monitor {}",
            cfg.report_url
        ),
    }
}

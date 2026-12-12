// Integration test: drive the real `report` code against a local HTTP server and
// confirm it classifies success/warning/failure the way the monitor expects.
// No external network, no Tor, no Docker.

use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::thread;
use std::time::Duration;

use tor_uptime_monitor::report::{report, ReportOutcome};

/// Serve exactly `responses` requests, replying with the given status line and a
/// tiny body. Returns the bound address.
fn serve(responses: usize, status_line: &'static str) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for _ in 0..responses {
            let Ok((mut stream, _)) = listener.accept() else {
                return;
            };
            // Read the request headers (until blank line) so the client sees a
            // normal exchange, then reply.
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut line = String::new();
            while reader.read_line(&mut line).map(|n| n > 0).unwrap_or(false) {
                if line == "\r\n" || line == "\n" {
                    break;
                }
                line.clear();
            }
            let body = "ok";
            let reply = format!(
                "{status_line}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
            let _ = stream.flush();
        }
    });
    format!("http://{addr}/")
}

#[test]
fn report_ok_below_threshold() {
    let url = serve(1, "HTTP/1.1 200 OK");
    assert_eq!(
        report(&url, 300, Duration::from_secs(5)),
        ReportOutcome::Ok(200)
    );
}

#[test]
fn report_warns_at_or_above_threshold() {
    let url = serve(1, "HTTP/1.1 500 Internal Server Error");
    assert_eq!(
        report(&url, 300, Duration::from_secs(5)),
        ReportOutcome::UnexpectedCode(500)
    );
}

#[test]
fn report_reports_failure_when_unreachable() {
    // Bind then drop to get a port that is almost certainly closed.
    let addr = {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        l.local_addr().unwrap()
    };
    let url = format!("http://{addr}/");
    match report(&url, 300, Duration::from_secs(2)) {
        ReportOutcome::Failed(_) => {}
        other => panic!("expected Failed, got {other:?}"),
    }
}

//! Library surface for tor-uptime-monitor. The binary in `main.rs` is a thin
//! wrapper; keeping the logic here lets integration tests exercise it without a
//! network or a Tor bootstrap.

pub mod config;
pub mod monitor;
pub mod report;
pub mod tor;

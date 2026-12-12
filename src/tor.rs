//! Tor access via Arti, plus a small ureq transport that routes requests
//! through Arti instead of the local network.
//!
//! Why not `arti_ureq::Connector::agent()` directly? Its resolver calls
//! `TorClient::resolve()`, which Arti rejects for `.onion` hosts, and the
//! connector re-parses the URI host anyway. We pair the upstream connector with
//! a placeholder resolver that never touches DNS; onion and clearnet both go
//! straight to Arti's `connect`.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use arti_client::config::TorClientConfigBuilder;
use arti_client::{BootstrapBehavior, TorClient};
use arti_ureq::tor_rtcompat::{PreferredRuntime, SpawnExt, ToplevelBlockOn};
use ureq::http::Uri;
use ureq::unversioned::resolver::{ArrayVec, ResolvedSocketAddrs, Resolver};
use ureq::unversioned::transport::{Connector, NativeTlsConnector, NextTimeout};
use ureq::Agent;

/// A shared Arti client handle, used to select which circuits a fetch uses.
pub type Client = Arc<TorClient<PreferredRuntime>>;

/// Bound on a response body read, to cap memory. A body larger than this is a
/// read error (a "down" result); 32 MiB is far above any real page we check.
const BODY_LIMIT: u64 = 32 * 1024 * 1024;

/// Owns a bootstrapped Arti client. Cheap to clone, so a copy can be moved to a
/// worker thread to bound a fetch by a wall-clock deadline.
#[derive(Clone)]
pub struct Tor {
    client: Client,
    timeout: Duration,
}

/// A [`Resolver`] that returns a placeholder address. The Arti connector ignores
/// it and connects over Tor by hostname, so no local DNS lookup happens and
/// `.onion` names work.
#[derive(Debug)]
struct TorResolver;

impl Resolver for TorResolver {
    fn resolve(
        &self,
        _uri: &Uri,
        _config: &ureq::config::Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let mut addrs: ResolvedSocketAddrs =
            ArrayVec::from_fn(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
        let _ = addrs.try_push(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0));
        Ok(addrs)
    }
}

impl Tor {
    /// Build a client and bootstrap it, blocking until Tor is ready.
    pub fn new(
        state_dir: &std::path::Path,
        cache_dir: &std::path::Path,
        timeout: Duration,
    ) -> Result<Self, String> {
        let runtime = PreferredRuntime::create().map_err(|e| format!("runtime: {e}"))?;

        let mut builder = TorClientConfigBuilder::from_directories(state_dir, cache_dir);
        // In containers the state dir is owned by the runtime user; skip the
        // strict permission checks Arti applies to user config dirs.
        builder.storage().permissions().dangerously_trust_everyone();
        builder
            .circuit_timing()
            .max_dirtiness(Duration::from_secs(600));
        let config = builder.build().map_err(|e| format!("config: {e}"))?;

        let client = TorClient::with_runtime(runtime.clone())
            .config(config)
            .bootstrap_behavior(BootstrapBehavior::OnDemand)
            .create_unbootstrapped()
            .map_err(|e| format!("client: {e}"))?;

        // Print bootstrap progress from a background task; best-effort.
        let mut events = client.bootstrap_events();
        let _ = runtime.spawn(async move {
            use futures::StreamExt;
            let mut last = String::new();
            while let Some(status) = events.next().await {
                if status.ready_for_traffic() {
                    println!("TOR: Bootstrapped 100%: ready");
                    break;
                }
                let line = status.to_string();
                if line != last {
                    println!("TOR: {line}");
                    last = line;
                }
            }
        });

        runtime
            .block_on(async { client.bootstrap().await })
            .map_err(|e| format!("bootstrap: {e}"))?;

        Ok(Tor { client, timeout })
    }

    /// Build a ureq agent that sends every request through Tor.
    fn agent(&self, client: Client) -> Agent {
        let connector =
            arti_ureq::Connector::with_tor_client(client).chain(NativeTlsConnector::default());
        let config = ureq::config::Config::builder()
            .timeout_global(Some(self.timeout))
            // Any completed response counts as reachable; never follow redirects.
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent(concat!("tor-uptime-monitor/", env!("CARGO_PKG_VERSION")))
            // We build ureq with native-tls only; ureq otherwise defaults to
            // rustls and panics.
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .build(),
            )
            .build();
        Agent::with_parts(config, connector, TorResolver)
    }

    /// Fetch `url` over Tor using the base client, returning the body.
    pub fn fetch(&self, url: &str) -> Result<String, FetchError> {
        self.fetch_with(self.client.clone(), url)
    }

    /// Fetch `url` over Tor using a specific client (e.g. an isolated one).
    pub fn fetch_with(&self, client: Client, url: &str) -> Result<String, FetchError> {
        let agent = self.agent(client);
        let mut response = agent.get(url).call().map_err(classify_error)?;
        // Read lossily (replace invalid UTF-8) so a page served in a non-UTF-8
        // charset still lets us match the marker, like httpx did. The limit
        // bounds memory; a body over it is a read error (a "down" result).
        response
            .body_mut()
            .with_config()
            .limit(BODY_LIMIT)
            .lossy_utf8(true)
            .read_to_string()
            .map_err(|e| FetchError::Failed(format!("reading body: {e}")))
    }

    /// Force the next fetch onto fresh circuits, approximating the old `NEWNYM`.
    /// Arti has no NEWNYM; a new isolation token makes new streams avoid
    /// existing circuits.
    pub fn isolated(&self) -> Client {
        self.client.isolated_client()
    }
}

/// A failed fetch, with enough detail to log usefully.
#[derive(Debug)]
pub enum FetchError {
    /// The request exceeded the configured timeout.
    Timeout,
    /// Any other failure (connection, circuit, body read).
    Failed(String),
}

/// Map a ureq error to our categories, calling out timeouts specifically.
///
/// Arti surfaces its own network timeouts as `Error::Io` with messages like
/// "timed out", not as `ureq::Error::Timeout`, so we also match on the text.
fn classify_error(error: ureq::Error) -> FetchError {
    if matches!(error, ureq::Error::Timeout(_))
        || error.to_string().to_ascii_lowercase().contains("timed out")
    {
        FetchError::Timeout
    } else {
        FetchError::Failed(error.to_string())
    }
}

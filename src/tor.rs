//! Tor access via Arti, plus a small ureq transport that routes requests
//! through Arti instead of the local network.
//!
//! Why not `arti_ureq::Connector::agent()` directly? Its resolver calls
//! `TorClient::resolve()`, which Arti deliberately rejects for `.onion` hosts
//! (`OnionAddressResolveRequest`), and the connector re-parses the URI host
//! anyway. So we pair the upstream connector with a placeholder resolver that
//! never touches DNS: onion and clearnet both go straight to Arti's `connect`.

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

/// Owns a bootstrapped Arti client and the settings needed to make requests.
pub struct Tor {
    client: Client,
    user_agent: String,
    timeout: Duration,
}

/// A [`Resolver`] that returns a placeholder address. The Arti connector ignores
/// it and connects over Tor by hostname, so no local DNS lookup happens and
/// `.onion` names work.
#[derive(Debug)]
struct TorResolver {
    port_fallback: u16,
}

impl Resolver for TorResolver {
    fn resolve(
        &self,
        uri: &Uri,
        _config: &ureq::config::Config,
        _timeout: NextTimeout,
    ) -> Result<ResolvedSocketAddrs, ureq::Error> {
        let port = uri.port_u16().unwrap_or(self.port_fallback);
        let mut addrs: ResolvedSocketAddrs =
            ArrayVec::from_fn(|_| SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), 0));
        let _ = addrs.try_push(SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), port));
        Ok(addrs)
    }
}

impl Tor {
    /// Build a client and bootstrap it, blocking until Tor is ready.
    pub fn new(
        state_dir: &std::path::Path,
        cache_dir: &std::path::Path,
        timeout: Duration,
        print_bootstrap: bool,
    ) -> Result<Self, String> {
        let runtime = PreferredRuntime::create().map_err(|e| format!("runtime: {e}"))?;

        let mut builder = TorClientConfigBuilder::from_directories(state_dir, cache_dir);
        // In containers the state dir is owned by the runtime user; skip the
        // strict permission checks Arti applies to user config dirs.
        builder.storage().permissions().dangerously_trust_everyone();
        // Fail faster on unhealthy circuits, mirroring the old torrc tuning.
        builder
            .circuit_timing()
            .max_dirtiness(Duration::from_secs(600));
        let config = builder.build().map_err(|e| format!("config: {e}"))?;

        let client = TorClient::with_runtime(runtime.clone())
            .config(config)
            .bootstrap_behavior(BootstrapBehavior::OnDemand)
            .create_unbootstrapped()
            .map_err(|e| format!("client: {e}"))?;

        if print_bootstrap {
            let mut events = client.bootstrap_events();
            // Print progress from a background task; ignore spawn failures since
            // logging is best-effort.
            let _ = runtime.spawn(async move {
                use futures::StreamExt;
                let mut last = String::new();
                while let Some(status) = events.next().await {
                    let line = status.to_string();
                    if status.ready_for_traffic() {
                        println!("TOR: Bootstrapped 100%: ready");
                        break;
                    }
                    if line != last {
                        println!("TOR: {line}");
                        last = line;
                    }
                }
            });
        }

        runtime
            .block_on(async { client.bootstrap().await })
            .map_err(|e| format!("bootstrap: {e}"))?;

        Ok(Tor {
            client,
            user_agent: format!("tor-uptime-monitor/{}", env!("CARGO_PKG_VERSION")),
            timeout,
        })
    }

    /// Build a ureq agent that sends every request through Tor.
    fn agent(&self, client: Client) -> Agent {
        let connector =
            arti_ureq::Connector::with_tor_client(client).chain(NativeTlsConnector::default());
        let config = ureq::config::Config::builder()
            .timeout_global(Some(self.timeout))
            // The old monitor never followed redirects; treat any status as a
            // completed fetch so 4xx/5xx still count as "reachable".
            .max_redirects(0)
            .http_status_as_error(false)
            .user_agent(self.user_agent.clone())
            // We build ureq with native-tls only, so tell it to use it (ureq
            // otherwise defaults to rustls and panics).
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .provider(ureq::tls::TlsProvider::NativeTls)
                    .build(),
            )
            .build();
        let resolver = TorResolver { port_fallback: 80 };
        Agent::with_parts(config, connector, resolver)
    }

    /// Fetch `url` over Tor using the base client, returning the response body
    /// on a completed request.
    pub fn fetch(&self, url: &str) -> Result<String, FetchError> {
        self.fetch_with(self.client.clone(), url)
    }

    /// Fetch `url` over Tor using a specific client (e.g. an isolated one).
    pub fn fetch_with(&self, client: Client, url: &str) -> Result<String, FetchError> {
        let agent = self.agent(client);
        let mut response = agent.get(url).call().map_err(classify_error)?;
        response
            .body_mut()
            .read_to_string()
            .map_err(|e| FetchError::Failed(format!("reading body: {e}")))
    }

    /// Force the next fetch onto fresh circuits, approximating the old `NEWNYM`
    /// behaviour. Arti has no NEWNYM; a new isolation token makes new streams
    /// avoid existing circuits.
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
fn classify_error(error: ureq::Error) -> FetchError {
    match error {
        ureq::Error::Timeout(_) => FetchError::Timeout,
        other => {
            let text = other.to_string();
            if text.contains("TTL expired") {
                FetchError::Failed("Tor circuit TTL expired".to_string())
            } else {
                FetchError::Failed(text)
            }
        }
    }
}

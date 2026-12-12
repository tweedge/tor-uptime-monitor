# Development notes

## Layout

- `src/config.rs` — reads env vars, mirrors the old Python names/defaults, validated by unit tests.
- `src/tor.rs` — builds the Arti client, prints bootstrap progress, and makes an HTTPS/Tor-capable ureq agent.
- `src/report.rs` — the clearnet report request (deliberately **not** over Tor).
- `src/monitor.rs` — the check/report/failure-count loop logic, kept network-free for testing.
- `src/main.rs` — wiring: config → Tor → loop → exit code.

## Why a custom resolver in `tor.rs`

`arti_ureq` ships an `Agent`, but its resolver calls `TorClient::resolve()`, which Arti
rejects for `.onion` hosts (`OnionAddressResolveRequest`). The connector re-parses the
URI host and connects over Tor anyway, so we pair the upstream connector with a tiny
placeholder `Resolver` that never touches DNS. Both onion and clearnet then go straight
to Arti's `connect`. If upstream fixes onion resolution, this can be deleted.

## Dependencies and the runtime image

- We keep upstream `arti-ureq` rather than copying its transport, for maintainability.
  It pulls in `arti-client`'s default features (native-tls + compression).
- `static-native-tls` (and `native-tls/vendored`) statically links OpenSSL, so the
  runtime image needs **no** `libssl` or CA files. `ldd` on the release binary shows only
  libc/libm/libgcc, which is why the distroless `cc` image is enough.
- ureq defaults to the rustls provider; because we build native-tls only, both agents set
  `TlsProvider::NativeTls` explicitly or ureq panics at request time.
- Root certificates for the clearnet report come from ureq's bundled
  `webpki-root-certs` (the `native-tls` feature enables it), so no system CA store is
  needed in the container.

## Tor state

Arti persists directory/guard state under `STATE_DIR`/`CACHE_DIR` (default
`/data/state`, `/data/cache`). Mount a volume to keep it across restarts; the monitor
also runs fine with ephemeral state (it just re-bootstraps).

## Behaviour preserved from the Python version

- Same env var names and defaults (note: the Python *code* default for
  `RESTART_AFTER_X_FAILURES` was `10`; the README said 5 — we use 10, matching the code).
- Content check is a plain substring test; any completed HTTP response (including 4xx/5xx)
  counts as reachable; redirects are not followed.
- On consecutive failures the process exits non-zero so the container restarts.
- `TEST_CI=ON` runs a short live self-test and exits 0/1.

## Improvements over the Python version

- Fixed a bug where a fetch timeout printed `FAIL` but still counted as success (and
  crashed if `MONITOR_TOR_CONTENTS` was set).
- Replaced `NEWNYM` (unavailable in Arti) with an isolation-token rotation after a
  failure, so the next check uses fresh circuits.

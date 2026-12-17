# Development notes

## Layout

- `src/config.rs` — reads env vars, mirrors the old Python names/defaults, validated by unit tests.
- `src/tor.rs` — builds the Arti client, prints bootstrap progress, and makes an HTTPS/Tor-capable ureq agent.
- `src/report.rs` — the clearnet report request (deliberately **not** over Tor).
- `src/monitor.rs` — the check/report/failure-count loop logic, kept network-free for testing.
- `src/main.rs` — wiring: config → Tor → loop → exit code.

## Why a custom resolver in `tor.rs`

`arti_ureq` ships an `Agent`, but its resolver calls `TorClient::resolve()`, which Arti rejects for `.onion` hosts (`OnionAddressResolveRequest`). The connector re-parses the URI host and connects over Tor anyway, so we pair the upstream connector with a tiny placeholder `Resolver` that never touches DNS. Both onion and clearnet then go straight to Arti's `connect`. If upstream fixes onion resolution, this can be deleted.

## Why the fetch runs on a worker thread

Arti's ureq transport blocks inside its own `block_on` while reading and ignores ureq's per-read timeout, so a reachable-but-stalled onion would hang the monitor forever (the old httpx read timeout bounded this). `main::check` runs the fetch on a thread and gives up after `MONITOR_TOR_TIMEOUT`. A blocked thread can't be killed, so the loop keeps the handle and refuses to start another fetch while it is still alive; that bounds lingering threads to one, even if a target stalls intermittently (which resets the failure counter).

## Known limitation: explicit ports

The upstream `arti_ureq` connector derives the port from the scheme only (80/443) and ignores an explicit `:port` in the URL. Onion services are essentially always on 80/443, so this is fine for the intended use; a non-default port is not supported.

## Memory tuning

Two env vars keep steady-state RAM low without affecting checks (one fetch per `MONITOR_SLEEP` seconds needs no real concurrency):

- `TOKIO_WORKER_THREADS=2` — tokio defaults its worker pool to the host's CPU count. On a 20-core host that is ~20 threads, each with its own glibc malloc arena. The runtime honors this env var at startup.
- `MALLOC_ARENA_MAX=2` — glibc keeps a per-thread arena and retains freed chunks rather than returning them to the OS, so a 20-thread process held ~78 MB of mostly-empty arenas. This caps the arena count.

Measured on a 20-core host: anon memory was ~93 MB with 21 threads and 5 arenas; with both set it is ~20 MiB and 3 threads, with fetch latency unchanged. These are set in the Dockerfile, the sample systemd unit, and `install.sh`. `TOKIO_WORKER_THREADS` applies on any platform; `MALLOC_ARENA_MAX` is a glibc knob and is inert elsewhere (e.g. musl).

## Dependencies and the runtime image

- We keep upstream `arti-ureq` rather than copying its transport, for maintainability. It pulls in `arti-client`'s default features (native-tls + compression).
- `static-native-tls` (and `native-tls/vendored`) statically links OpenSSL, so the runtime image needs **no** `libssl` or CA files. `ldd` on the release binary shows only libc/libm/libgcc, which is why the distroless `cc` image is enough.
- ureq defaults to the rustls provider; because we build native-tls only, both agents set `TlsProvider::NativeTls` explicitly or ureq panics at request time.
- Root certificates for the clearnet report come from ureq's bundled `webpki-root-certs` (the `native-tls` feature enables it), so no system CA store is needed in the container.

## Tor state

Arti persists directory/guard state under `STATE_DIR`/`CACHE_DIR` (default `/data/state`, `/data/cache`). Mount a volume to keep it across restarts; the monitor also runs fine with ephemeral state (it just re-bootstraps).

## Behaviour preserved from the Python version

- Same env var names and defaults (note: the Python *code* default for `RESTART_AFTER_X_FAILURES` was `10`; the README said 5 — we use 10, matching the code).
- Content check is a plain substring test; any completed HTTP response (including 4xx/5xx) counts as reachable; redirects are not followed.
- On consecutive failures the process exits non-zero so the container restarts.
- `TEST_CI=ON` runs a short live self-test and exits 0/1.

## Improvements over the Python version

- Fixed a bug where a fetch timeout printed `FAIL` but still counted as success (and crashed if `MONITOR_TOR_CONTENTS` was set).
- Replaced `NEWNYM` (unavailable in Arti) with an isolation-token rotation after a failure, so the next check uses fresh circuits.
- Bounded the fetch with a wall-clock deadline so a stalled onion can't hang forever.

## Notes on `PRINT_TOR_MESSAGES`

Arti exposes bootstrap progress as an event stream; that is what we print. There is no `tracing` subscriber wired up, so a full Arti log dump isn't available — `PRINT_TOR_MESSAGES` is accepted for compatibility but only bootstrap progress is shown.

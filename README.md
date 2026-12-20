# tor-uptime-monitor

[![CI](https://github.com/tweedge/tor-uptime-monitor/actions/workflows/ci.yml/badge.svg)](https://github.com/tweedge/tor-uptime-monitor/actions/workflows/ci.yml)
[![DockerHub Link](https://img.shields.io/docker/pulls/tweedge/tor-uptime-monitor)](https://hub.docker.com/r/tweedge/tor-uptime-monitor)
[![License](https://img.shields.io/github/license/tweedge/tor-uptime-monitor)](https://github.com/tweedge/tor-uptime-monitor)
[![hey i'm tweedge](https://chris.partridge.tech/images/badges/blog.svg)](https://chris.partridge.tech)
[![i do nerd stuff](https://chris.partridge.tech/images/badges/mastodon.svg)](https://cybersecurity.theater/@tweedge)
[![come say hi](https://chris.partridge.tech/images/badges/bluesky.svg)](https://bsky.app/profile/tweedge.net)

Periodically checks that a Tor (`.onion`) site is online and, when it is, pings a (clearnet) uptime monitor. It exists so an onion site's uptime can drive the emails/texts/reminders you already get from normal uptime services.

Tor is **embedded**: this is a small Rust binary using [Arti](https://arti.torproject.org/) (Tor implemented in Rust), so there is no bundled Tor daemon to manage and nothing to talk to over a control port. The Docker image is distroless, non-root, and needs no shell or package manager at runtime.

## Quick start (Docker)

```
docker run --detach \
    --name tor-uptime-monitor \
    --restart=always \
    -e MONITOR_TOR_URL=http://youronionaddress.onion/ \
    -e UPTIME_REPORT_URL=https://ping.example.com/your-uuid \
    tweedge/tor-uptime-monitor
```

### Configuration

Two variables **must** be set (the process exits if they're missing):

* `MONITOR_TOR_URL` — the URL to check over Tor, e.g. your onion site.
* `UPTIME_REPORT_URL` — the clearnet URL to hit when the check succeeds.

Optional, in rough order of usefulness:

* `MONITOR_TOR_CONTENTS` — a string that must appear in the page, so an error page isn't counted as "up". **Strongly recommended.**
* `MONITOR_SLEEP` — seconds between checks (default: `30`).
* `MONITOR_TOR_TIMEOUT` — per-request timeout in seconds (default: `30`).
* `RESTART_AFTER_X_FAILURES` — consecutive failures before exiting non-zero, so a `--restart=always` policy starts a fresh container (default: `10`).
* `PRINT_TOR_MESSAGES` — accepted for compatibility; the monitor always prints Tor bootstrap progress (Arti does not expose a full log stream here).
* `UPTIME_REPORT_RESPONSE_CODE_UNDER` — report response codes at or above this log a warning (default: `300`).

A successful check reports to `UPTIME_REPORT_URL`; a failing check does not, so the monitor goes quiet and your uptime service raises the alarm. Any completed HTTP response counts as reachable (the body is not inspected unless `MONITOR_TOR_CONTENTS` is set), and redirects are not followed — same as before.

### Keeping it updated

A live self-test (fetch a real onion over Tor) gates publishing to `tweedge/tor-uptime-monitor:latest`. [Watchtower](https://hub.docker.com/r/containrrr/watchtower) can keep your copy current with your settings intact.

## Running without Docker

Precompiled, self-contained tarballs (amd64/arm64) are attached to each [release](https://github.com/tweedge/tor-uptime-monitor/releases); the binary bundles Arti and a statically linked TLS stack, so no Rust or Tor install is needed.

```
# binary only
curl -fsSL https://raw.githubusercontent.com/tweedge/tor-uptime-monitor/main/scripts/install.sh | sh

# binary + a systemd service (run as root)
sudo MONITOR_TOR_URL=http://youronionaddress.onion/ \
     UPTIME_REPORT_URL=https://ping.example.com/your-uuid \
     MONITOR_TOR_CONTENTS=Welcome \
     INSTALL_SERVICE=1 \
     sh -c "$(curl -fsSL https://raw.githubusercontent.com/tweedge/tor-uptime-monitor/main/scripts/install.sh)"
```

A sample unit lives at [`deploy/tor-uptime-monitor.service`](deploy/tor-uptime-monitor.service).

Running the binary directly needs a writable place for Arti's state. Set `STATE_DIR` and `CACHE_DIR` (defaults are `/data/state` and `/data/cache`, which only work if `/data` is writable), e.g.:

```
STATE_DIR=$HOME/.local/state/tor-uptime-monitor/state \
CACHE_DIR=$HOME/.cache/tor-uptime-monitor \
MONITOR_TOR_URL=http://youronionaddress.onion/ \
UPTIME_REPORT_URL=https://ping.example.com/your-uuid \
tor-uptime-monitor
```

When using Docker, mount a **named** volume (not a bind mount) at `/data` to keep Arti state across restarts while preserving the image's ownership, e.g. `-v tor-uptime-monitor-data:/data`.

## Development

```
cargo test            # config, content-matching, failure counting (no network)
cargo clippy --all-targets -- -D warnings
cargo fmt --all
TEST_CI=ON cargo run  # live self-test: fetch a real onion, report, exit 0/1
```

Releases are cut by pushing a `vX.Y.Z` tag (suffixed tags like `v1.0.0-rc.1` publish as prereleases); see `.github/workflows/release.yml`.

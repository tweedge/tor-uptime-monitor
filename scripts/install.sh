#!/bin/sh
# Installs a precompiled tor-uptime-monitor release on Linux (amd64 or arm64),
# and optionally sets it up to run as a systemd service.
#
#   curl -fsSL https://raw.githubusercontent.com/tweedge/tor-uptime-monitor/main/scripts/install.sh | sh
#
# The binary is self-contained (Arti + a statically linked OpenSSL are compiled
# in); no Rust toolchain or Tor install is required. It runs on Ubuntu 22.04+ /
# Debian 12+ (glibc 2.35+).
#
# Environment variables:
#   VERSION=vX.Y.Z        release tag to install (default: latest)
#   PREFIX=/usr/local     install prefix; binary -> $PREFIX/bin
#                         (default: /usr/local as root, ~/.local otherwise)
#   INSTALL_SERVICE=1     also install + enable a systemd *system* service
#   MONITOR_TOR_URL=...   URL to check over Tor (required for the service)
#   UPTIME_REPORT_URL=... URL to hit on success (required for the service)
#   MONITOR_TOR_CONTENTS= optional substring that must appear in the page
#   MONITOR_SLEEP=30      seconds between checks
#   STATE_DIR=/var/lib/tor-uptime-monitor   Arti state (service)
set -e

REPO="tweedge/tor-uptime-monitor"
VERSION="${VERSION:-latest}"

say() { echo "tor-uptime-monitor install: $*"; }
die() {
  echo "tor-uptime-monitor install: $*" >&2
  exit 1
}
need() {
  command -v "$1" >/dev/null 2>&1 || die "this script needs '$1', which isn't on your PATH"
}
need curl
need tar

os="$(uname -s)"
[ "$os" = "Linux" ] || die "unsupported OS '$os'. Releases are Linux-only; grab one manually from https://github.com/${REPO}/releases"

arch="$(uname -m)"
case "$arch" in
  x86_64 | amd64) arch=amd64 ;;
  aarch64 | arm64) arch=arm64 ;;
  *) die "unsupported architecture '$arch'. Only amd64 and arm64 releases are built; see https://github.com/${REPO}/releases" ;;
esac

if [ "$VERSION" = "latest" ]; then
  say "checking for the latest release..."
  VERSION="$(curl -fsSL "https://api.github.com/repos/${REPO}/releases/latest" \
    | grep -o '"tag_name": *"[^"]*"' | head -1 | cut -d '"' -f4)"
  [ -n "$VERSION" ] || die "could not determine the latest release from the GitHub API (set VERSION=vX.Y.Z to skip this)"
fi

asset="tor-uptime-monitor-${VERSION}-linux-${arch}.tar.gz"
url="https://github.com/${REPO}/releases/download/${VERSION}/${asset}"

if [ -z "${PREFIX:-}" ]; then
  if [ "$(id -u)" = "0" ] || [ -w /usr/local/bin ]; then
    PREFIX=/usr/local
  else
    PREFIX="${HOME}/.local"
  fi
fi
BIN_DIR="${PREFIX}/bin"

tmpdir="$(mktemp -d)"
trap 'rm -rf "$tmpdir"' EXIT INT TERM

say "downloading ${url}"
curl -fsSL "$url" -o "${tmpdir}/${asset}" \
  || die "download failed - is '${VERSION}' a real release with a linux/${arch} build?"

# Verify against the release's SHA256SUMS when it is available (best effort).
if curl -fsSL "https://github.com/${REPO}/releases/download/${VERSION}/SHA256SUMS" \
     -o "${tmpdir}/SHA256SUMS" 2>/dev/null; then
  if command -v sha256sum >/dev/null 2>&1; then
    expected="$(awk -v a="${asset}" '{n=$2; sub(/^\.\//,"",n); if(n==a){print $1; exit}}' "${tmpdir}/SHA256SUMS")"
    if [ -n "$expected" ]; then
      actual="$(sha256sum "${tmpdir}/${asset}" | awk '{print $1}')"
      [ "$expected" = "$actual" ] || die "checksum mismatch for ${asset}"
      say "checksum ok"
    else
      say "note: ${asset} not listed in SHA256SUMS; skipping checksum check"
    fi
  fi
fi

tar -C "$tmpdir" -xzf "${tmpdir}/${asset}"
pkg="${tmpdir}/tor-uptime-monitor-${VERSION}-linux-${arch}"
[ -x "${pkg}/tor-uptime-monitor" ] || die "archive did not contain tor-uptime-monitor"

mkdir -p "$BIN_DIR"
mv "${pkg}/tor-uptime-monitor" "${BIN_DIR}/tor-uptime-monitor"
chmod +x "${BIN_DIR}/tor-uptime-monitor"

say "installed ${VERSION} to ${BIN_DIR}/tor-uptime-monitor"

case ":${PATH}:" in
  *":${BIN_DIR}:"*) ;;
  *) say "note: ${BIN_DIR} isn't on your PATH. Add it, e.g.: export PATH=\"${BIN_DIR}:\$PATH\"" ;;
esac

# --- Optional: install and enable a systemd system service. -----------------
if [ "${INSTALL_SERVICE:-0}" = "1" ]; then
  need systemctl
  [ "$(id -u)" = "0" ] || die "INSTALL_SERVICE=1 writes a system unit; run this script as root (e.g. sudo)"

  [ -n "${MONITOR_TOR_URL:-}" ] || die "MONITOR_TOR_URL is required when INSTALL_SERVICE=1"
  [ -n "${UPTIME_REPORT_URL:-}" ] || die "UPTIME_REPORT_URL is required when INSTALL_SERVICE=1"
  MONITOR_SLEEP="${MONITOR_SLEEP:-30}"
  STATE_DIR="${STATE_DIR:-/var/lib/tor-uptime-monitor}"
  TOKIO_WORKER_THREADS="${TOKIO_WORKER_THREADS:-2}"
  MALLOC_ARENA_MAX="${MALLOC_ARENA_MAX:-2}"

  # Reject control characters/newlines in every value: they would corrupt the
  # EnvironmentFile or inject directives into the unit. STATE_DIR, BIN_DIR and
  # MONITOR_SLEEP are interpolated directly into the unit, so they additionally
  # must not contain '%' (a systemd specifier); STATE_DIR must be absolute.
  # Contents may contain spaces (legit page text); URLs may not.
  for v in "$MONITOR_TOR_URL" "$UPTIME_REPORT_URL" "$STATE_DIR" "$BIN_DIR" "$MONITOR_SLEEP" "$TOKIO_WORKER_THREADS" "$MALLOC_ARENA_MAX"; do
    case "$v" in
      *[[:cntrl:]]*) die "service values must not contain control characters (got: '$v')" ;;
    esac
  done
  case "${MONITOR_TOR_CONTENTS:-}" in
    *[[:cntrl:]]*) die "MONITOR_TOR_CONTENTS must not contain control characters" ;;
  esac
  case "$STATE_DIR" in
    /*) ;;
    *) die "STATE_DIR must be an absolute path (got: '$STATE_DIR')" ;;
  esac
  for v in "$STATE_DIR" "$BIN_DIR"; do
    case "$v" in
      *' '* | *'%'*) die "paths must not contain spaces or '%' (got: '$v')" ;;
    esac
  done
  case "$MONITOR_SLEEP" in
    *[!0-9]* | '') die "MONITOR_SLEEP must be a whole number of seconds (got: '$MONITOR_SLEEP')" ;;
  esac
  # tokio panics (and glibc misbehaves) on a zero value, so require >= 1 here.
  # Check the numeric value, not just the literal "0", so leading-zero forms like
  # "00" (which parse to 0) are rejected too.
  for v in "$TOKIO_WORKER_THREADS" "$MALLOC_ARENA_MAX"; do
    case "$v" in
      *[!0-9]* | '') die "expected a whole number >= 1 (got: '$v')" ;;
    esac
    [ "$v" -ge 1 ] || die "expected a whole number >= 1 (got: '$v')"
  done

  # A dedicated, unprivileged user owns the Arti state directory.
  if ! id tor-uptime-monitor >/dev/null 2>&1; then
    useradd --system --home-dir "$STATE_DIR" --shell /usr/sbin/nologin tor-uptime-monitor \
      || die "could not create the tor-uptime-monitor system user"
  fi
  mkdir -p "${STATE_DIR}/state" "${STATE_DIR}/cache"
  chown -R tor-uptime-monitor:tor-uptime-monitor "$STATE_DIR"

  unit_dir="/etc/systemd/system"
  env_file="${STATE_DIR}/tor-uptime-monitor.env"
  {
    echo "MONITOR_TOR_URL=${MONITOR_TOR_URL}"
    echo "UPTIME_REPORT_URL=${UPTIME_REPORT_URL}"
    [ -n "${MONITOR_TOR_CONTENTS:-}" ] && echo "MONITOR_TOR_CONTENTS=${MONITOR_TOR_CONTENTS}"
    echo "MONITOR_SLEEP=${MONITOR_SLEEP}"
    echo "STATE_DIR=${STATE_DIR}/state"
    echo "CACHE_DIR=${STATE_DIR}/cache"
    # Memory tuning (see DEVELOPMENT.md): cap the tokio worker pool and glibc arenas.
    echo "TOKIO_WORKER_THREADS=${TOKIO_WORKER_THREADS:-2}"
    echo "MALLOC_ARENA_MAX=${MALLOC_ARENA_MAX:-2}"
  } > "$env_file"
  chmod 600 "$env_file"
  chown tor-uptime-monitor:tor-uptime-monitor "$env_file"

  cat > "${unit_dir}/tor-uptime-monitor.service" <<EOF
[Unit]
Description=tor-uptime-monitor (checks a Tor site, pings a clearnet monitor)
Documentation=https://github.com/${REPO}
After=network-online.target
Wants=network-online.target

[Service]
Type=simple
User=tor-uptime-monitor
Group=tor-uptime-monitor
EnvironmentFile=${env_file}
ExecStart=${BIN_DIR}/tor-uptime-monitor
Restart=always
RestartSec=10

NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
ReadWritePaths=${STATE_DIR}
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX

[Install]
WantedBy=multi-user.target
EOF

  systemctl daemon-reload
  systemctl enable --now tor-uptime-monitor.service

  say "service 'tor-uptime-monitor' enabled and started"
  say "  status : systemctl status tor-uptime-monitor"
  say "  logs   : journalctl -u tor-uptime-monitor -f"
  say "  config : ${env_file}"
fi

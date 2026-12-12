#!/usr/bin/env bash
# Build a self-contained tor-uptime-monitor release tarball for one architecture.
#
# The binary statically links OpenSSL (via native-tls' vendored build) and
# bundles Arti, so the tarball contains just the executable. It needs only a
# glibc + libgcc runtime, which any Ubuntu 22.04+ / Debian 12+ host has.
#
# Layout inside the tarball (matches scripts/install.sh):
#   tor-uptime-monitor-vX.Y.Z-linux-<arch>/tor-uptime-monitor
#
# Usage:  scripts/build-release.sh [arch]
#   arch defaults to the host's uname -m mapping (amd64 / arm64).
# Env:    OUT_DIR   output directory (default: dist)
#         VERSION   version string baked into the tarball name (default: git)
set -euo pipefail

cd "$(dirname "$0")/.."

OUT_DIR="${OUT_DIR:-dist}"
# Refuse dangerous output dirs: we clear it before writing (as root in CI/docker),
# so OUT_DIR must resolve to a path *inside* the repo checkout and nowhere else.
# Anything absolute, outside the repo, or equal to the repo root is rejected.
command -v realpath >/dev/null 2>&1 || { echo "this script requires 'realpath' (coreutils)" >&2; exit 1; }
abs_out="$(realpath -m -- "$OUT_DIR")"
abs_repo="$(realpath -m -- "$PWD")"
case "$abs_out" in
  "$abs_repo"/*) ;;
  *)
    echo "refusing unsafe OUT_DIR '$OUT_DIR' (resolves to '$abs_out', not inside '$abs_repo')" >&2
    exit 1 ;;
esac
rm -rf "${abs_out:?}"/* 2>/dev/null || true
mkdir -p "$abs_out"

VERSION="${VERSION:-$(git describe --tags --always --dirty 2>/dev/null || echo dev)}"

host_arch="$(uname -m)"
case "$host_arch" in
  x86_64 | amd64) default_arch=amd64 ;;
  aarch64 | arm64) default_arch=arm64 ;;
  *) echo "unsupported build arch '$host_arch' (need x86_64 or aarch64)" >&2; exit 1 ;;
esac
ARCH="${1:-$default_arch}"

echo "building tor-uptime-monitor ${VERSION} for linux/${ARCH}..."
cargo build --release --locked --bin tor-uptime-monitor

# The [arch] argument only names the tarball; make sure the binary really is
# that architecture (catches cross-build/environment mistakes).
case "$ARCH" in
  amd64) want_machine="x86-64" ;;
  arm64) want_machine="aarch64" ;;
  *) echo "unsupported arch '$ARCH' (need amd64 or arm64)" >&2; exit 1 ;;
esac
if command -v file >/dev/null 2>&1; then
  got_machine="$(file -b target/release/tor-uptime-monitor | grep -oE 'x86-64|aarch64' | head -1)"
  [ "$got_machine" = "$want_machine" ] \
    || { echo "binary arch '$got_machine' does not match requested '$want_machine'" >&2; exit 1; }
  echo "ok: binary arch is ${got_machine}"
else
  echo "note: 'file' not found; skipping binary arch verification" >&2
fi

name="tor-uptime-monitor-${VERSION}-linux-${ARCH}"
stage="$(mktemp -d)"
trap 'rm -rf "$stage"' EXIT
pkg="${stage}/${name}"
mkdir -p "${pkg}"

cp target/release/tor-uptime-monitor "${pkg}/tor-uptime-monitor"
chmod +x "${pkg}/tor-uptime-monitor"

tar -C "$stage" -czf "${OUT_DIR}/${name}.tar.gz" "$name"
echo "wrote ${OUT_DIR}/${name}.tar.gz"

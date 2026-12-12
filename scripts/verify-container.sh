#!/usr/bin/env bash
# Verify the built container image actually monitors over Tor.
#
# Runs the image with TEST_CI=ON, which fetches the maintainer's onion site and
# reports to a clearnet URL, then exits 0 on success. Because this hits the live
# Tor network, it is retried a few times to absorb transient circuit failures
# (the original short_test_with_retry.sh did the same).
#
# Usage: scripts/verify-container.sh <image> [max_retries]
set -euo pipefail

IMAGE="${1:?usage: verify-container.sh <image> [max_retries]}"
MAX_RETRY="${2:-5}"

for attempt in $(seq 1 "$MAX_RETRY"); do
  echo "verify-container: attempt ${attempt}/${MAX_RETRY} against ${IMAGE}"
  # Bound each run: if Tor cannot bootstrap, the process may hang, and we don't
  # want the CI job to sit for the full default timeout.
  if timeout 600 docker run --rm -e TEST_CI=ON "$IMAGE"; then
    echo "verify-container: OK"
    exit 0
  fi
  echo "verify-container: attempt ${attempt} failed; retrying in 5s"
  sleep 5
done

echo "verify-container: ran out of retries" >&2
exit 1

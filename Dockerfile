# Build stage: compile the static-OpenSSL Rust binary (Debian, full toolchain).
# static-native-tls vendors and statically links OpenSSL, so the runtime image
# needs no libssl or CA bundle files; only glibc + libgcc are required, which the
# distroless cc image provides.
FROM rust:1-slim-bookworm AS builder

RUN apt-get update && apt-get install -y --no-install-recommends \
      build-essential pkg-config perl \
    && rm -rf /var/lib/apt/lists/*

WORKDIR /src
COPY Cargo.toml Cargo.lock ./
COPY src ./src
RUN cargo build --release --locked

# Arti creates its state/cache directories at startup, but it can only create
# them under a writable parent. Pre-create /data with the runtime user's
# ownership so the monitor works with no volume mounted (distroless nonroot is
# uid/gid 65532 and "/" is read-only).
RUN mkdir -p /data/state /data/cache

# Runtime stage: distroless cc (ships glibc/libgcc), running as nonroot.
# No shell, package manager, Tor daemon, or Python: Arti is compiled in.
FROM gcr.io/distroless/cc-debian12:nonroot

COPY --from=builder /src/target/release/tor-uptime-monitor /tor-uptime-monitor
COPY --from=builder --chown=nonroot:nonroot /data /data

USER nonroot:nonroot
WORKDIR /home/nonroot

# Arti keeps directory/guard state here; mount a volume at /data to keep it
# across restarts (optional -- the monitor also runs with ephemeral state).
ENV STATE_DIR=/data/state
ENV CACHE_DIR=/data/cache

# Memory tuning (see DEVELOPMENT.md). tokio sizes its worker pool to the host's
# CPU count and glibc keeps a malloc arena per allocating thread, so on a big
# host the process holds many MB of mostly-empty arenas. One fetch every
# MONITOR_SLEEP seconds needs almost no concurrency, so cap the pool and arenas.
ENV TOKIO_WORKER_THREADS=2
ENV MALLOC_ARENA_MAX=2

ENTRYPOINT ["/tor-uptime-monitor"]

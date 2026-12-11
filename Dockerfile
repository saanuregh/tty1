# Stage 1: Build
FROM rust:1.100-slim-trixie AS builder
RUN apt-get update && apt-get install -y --no-install-recommends perl make && rm -rf /var/lib/apt/lists/*
WORKDIR /app

# Build dependencies in their own cached layer.
COPY Cargo.toml Cargo.lock ./
RUN mkdir src && echo "fn main(){}" > src/main.rs \
    && cargo build --release --locked --features vendored-tls \
    && rm -rf src

# build.rs bundles the frontend with Bun. The tag follows the version in
# mise.toml (mise run lint checks it), as the Rust image follows its minor.
COPY --from=docker.io/oven/bun:1.4-slim /usr/local/bin/bun /usr/local/bin/bun

COPY build.rs tsconfig.json ./
COPY src/ src/
RUN touch src/main.rs && cargo build --release --locked --features vendored-tls \
    && mkdir -p /state

# Stage 2: Runtime
FROM gcr.io/distroless/cc-debian13:latest
COPY --chown=65532:65532 --from=builder /state /state
COPY --from=builder /app/target/release/tty1 /tty1
USER 65532:65532
ENV RUST_LOG=info
# Persisted snapshot and Reddit session. Compose mounts a volume here.
ENV STATE_DIR=/state
EXPOSE 3000
# On a cold start /api/health is 503 until HN first publishes; restored state
# makes it 200 at once. GitHub and Reddit do not gate health. The long
# start-period covers slow DNS/TLS or a failed HN cycle. Plain Docker never
# restarts on health status; only orchestrators act on it.
HEALTHCHECK --interval=30s --timeout=5s --start-period=180s --retries=3 \
  CMD ["/tty1", "healthcheck"]
CMD ["/tty1"]

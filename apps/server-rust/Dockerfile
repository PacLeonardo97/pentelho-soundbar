# syntax=docker/dockerfile:1.7
# Multi-stage Dockerfile for SoundBot Rust Backend (ARM64 / Raspberry Pi 5 + AMD64)

FROM rust:1.100-slim-bookworm AS builder

WORKDIR /build

RUN apt-get update && apt-get install -y --no-install-recommends \
    build-essential \
    ca-certificates \
    cmake \
    curl \
    pkg-config \
    libssl-dev \
    && rm -rf /var/lib/apt/lists/*

# Copy SQLite migrations (embedded at compile time via include_str!) and Rust crate
COPY apps/server/migrations /build/apps/server/migrations
COPY apps/server-rust /build/apps/server-rust

WORKDIR /build/apps/server-rust
RUN cargo build --release --locked

FROM debian:bookworm-slim AS runtime

RUN apt-get update && apt-get install -y --no-install-recommends \
    ca-certificates \
    curl \
    ffmpeg \
    python3 \
    && curl -fsSL https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp -o /usr/local/bin/yt-dlp \
    && chmod a+rx /usr/local/bin/yt-dlp \
    && rm -rf /var/lib/apt/lists/*

RUN groupadd --system soundbot \
    && useradd --system --gid soundbot --home-dir /app --shell /usr/sbin/nologin soundbot \
    && mkdir -p /app/data \
    && chown -R soundbot:soundbot /app

WORKDIR /app
COPY --from=builder /build/apps/server-rust/target/release/soundbot-server /usr/local/bin/soundbot-server

USER soundbot

ENV NODE_ENV=production \
    LOG_LEVEL=info \
    SERVER_PORT=3030 \
    DATA_DIR=/app/data

EXPOSE 3030

HEALTHCHECK --interval=30s --timeout=5s --start-period=10s --retries=3 \
    CMD curl -fsS http://127.0.0.1:3030/api/health || exit 1

ENTRYPOINT ["/usr/local/bin/soundbot-server"]

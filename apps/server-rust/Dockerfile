# syntax=docker/dockerfile:1.7

# Native provider installation is explicit at image build time. Build tools are
# separate from the provider runtime; inference never invokes an interpreter.
FROM debian:bookworm-slim AS voice-native
ARG TARGETARCH
RUN --mount=type=cache,id=voice-native-apt-cache-${TARGETARCH},target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=voice-native-apt-lists-${TARGETARCH},target=/var/lib/apt/lists,sharing=locked \
    apt-get update && apt-get install -y --no-install-recommends \
        build-essential ca-certificates clang-format cmake curl git patch unzip
WORKDIR /build
COPY scripts/setup-native-voice.sh scripts/prepare-native-voice-runtime.sh scripts/
COPY apps/server-rust/native/voice apps/server-rust/native/voice
RUN --mount=type=cache,id=soundbot-native-voice-${TARGETARCH},target=/voice-native-cache,sharing=locked \
    bash scripts/setup-native-voice.sh /voice-native-cache \
    && bash scripts/prepare-native-voice-runtime.sh /voice-native-cache/install /out/voice-native

FROM debian:bookworm-slim AS voice-native-runtime
RUN apt-get update && apt-get install -y --no-install-recommends libatomic1 libgomp1 libstdc++6 \
    && rm -rf /var/lib/apt/lists/*
COPY --from=voice-native /out/voice-native /opt/voice-native

# ============================================================
# BUILD
# ============================================================

FROM rust:1.100.1-slim-bookworm AS builder
ARG CARGO_BUILD_JOBS=2

ARG TARGETARCH

WORKDIR /build

RUN --mount=type=cache,id=rust-apt-cache-${TARGETARCH},target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=rust-apt-lists-${TARGETARCH},target=/var/lib/apt/lists,sharing=locked \
    rm -f /etc/apt/apt.conf.d/docker-clean \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
        build-essential \
        ca-certificates \
        clang \
        cmake \
        curl \
        libclang-dev \
        pkg-config

WORKDIR /build/apps/server-rust

# Download and cache Rust dependencies
COPY apps/server-rust/Cargo.toml apps/server-rust/Cargo.lock ./
COPY apps/server-rust/patches ./patches

RUN --mount=type=cache,id=soundbot-cargo-registry,target=/usr/local/cargo/registry,sharing=shared \
    --mount=type=cache,id=soundbot-cargo-git,target=/usr/local/cargo/git,sharing=shared \
    mkdir -p src && touch src/lib.rs \
    && cargo fetch --locked --target "$(rustc -vV | sed -n 's/^host: //p')" \
    && rm -rf src

# Copy application source code, migrations and assets
COPY apps/server-rust ./

# Compile using persistent Cargo caches.
# Disable host-CPU GGML_NATIVE detection so images built on ARMv9 CI runners
# (e.g. GitHub ubuntu-24.04-arm Cobalt 100 / Neoverse-N2 with +i8mm/+sve/+sve2)
# never emit illegal instructions (SIGILL) on Raspberry Pi 5 Cortex-A76 (ARMv8.2-A),
# while preserving NEON, DotProd, and FP16 optimizations supported by Cortex-A76.
RUN --mount=type=cache,id=soundbot-cargo-registry,target=/usr/local/cargo/registry,sharing=shared \
    --mount=type=cache,id=soundbot-cargo-git,target=/usr/local/cargo/git,sharing=shared \
    --mount=type=cache,id=soundbot-cargo-target-${TARGETARCH},target=/build/apps/server-rust/target,sharing=locked \
    GGML_NATIVE=OFF \
    GGML_CPU_ARM_ARCH="$(if [ "$TARGETARCH" = "arm64" ]; then echo "armv8.2-a+dotprod+fp16"; fi)" \
    cargo build --release --locked \
    && install -Dm755 target/release/soundbot-server /out/soundbot-server

# ============================================================
# RUNTIME
# ============================================================

FROM debian:bookworm-slim AS runtime

ARG TARGETARCH

# Exclude manuals/locales while preserving the copyright/license files.
# Apply before installation: removing files in later layers cannot shrink them.
RUN printf '%s\n' 'path-exclude=/usr/share/man/*' 'path-exclude=/usr/share/locale/*' \
    'path-exclude=/usr/share/doc/*' 'path-include=/usr/share/doc/*/copyright' \
    'path-include=/usr/share/doc/*/LICENSE*' 'path-include=/usr/share/doc/*/COPYING*' \
    'path-include=/usr/share/doc/*/NOTICE*' > /etc/dpkg/dpkg.cfg.d/01-runtime-docs

RUN --mount=type=cache,id=runtime-apt-cache-${TARGETARCH},target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=runtime-apt-lists-${TARGETARCH},target=/var/lib/apt/lists,sharing=locked \
    rm -f /etc/apt/apt.conf.d/docker-clean \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
        ca-certificates \
        curl \
        docker.io \
        espeak-ng \
        ffmpeg \
        gosu \
        iproute2 \
        libatomic1 \
        libgomp1 \
        libstdc++6 \
        python3 \
    && curl -fsSL \
        https://github.com/yt-dlp/yt-dlp/releases/latest/download/yt-dlp \
        -o /usr/local/bin/yt-dlp \
    && chmod a+rx /usr/local/bin/yt-dlp \
    && rm -rf /var/log/apt/* /var/log/dpkg.log /var/cache/debconf/*


RUN groupadd --system soundbot \
    && useradd --system \
        --gid soundbot \
        --home-dir /app \
        --shell /usr/sbin/nologin \
        soundbot \
    && mkdir -p /app/data \
    && chown -R soundbot:soundbot /app

WORKDIR /app

COPY --from=builder /out/soundbot-server /usr/local/bin/soundbot-server
COPY --from=voice-native-runtime /opt/voice-native /opt/voice-native

RUN printf '#!/bin/sh\nset -e\nDATA="${DATA_PATH:-${DATA_DIR:-/app/data}}"\nmkdir -p "$DATA/models/whisper" "$DATA/models/piper" "$DATA/models/kws"\nchown -R soundbot:soundbot "$DATA"\nexec gosu soundbot /usr/local/bin/soundbot-server "$@"\n' > /usr/local/bin/docker-entrypoint.sh \
    && chmod +x /usr/local/bin/docker-entrypoint.sh

ARG BUILD_GIT_SHA=unknown
LABEL org.opencontainers.image.source="https://github.com/PacLeonardo97/pentelho-soundbar" \
      org.opencontainers.image.revision=${BUILD_GIT_SHA}

ENV NODE_ENV=production \
    RUNNING_IN_DOCKER=true \
    BUILD_GIT_SHA=${BUILD_GIT_SHA} \
    LOG_LEVEL=info \
    SERVER_PORT=3030 \
    DATA_PATH=/app/data \
    DATA_DIR=/app/data \
    PIPER_BIN=/opt/voice-native/bin/piper_exe \
    VOSK_WORKER_BIN=/opt/voice-native/bin/soundbot-vosk-worker \
    ESPEAK_BIN=/usr/bin/espeak-ng

EXPOSE 3030

HEALTHCHECK --interval=10s --timeout=5s --start-period=15s --retries=3 \
    CMD curl -fsS http://127.0.0.1:3030/api/health || exit 1

ENTRYPOINT ["/usr/local/bin/docker-entrypoint.sh"]

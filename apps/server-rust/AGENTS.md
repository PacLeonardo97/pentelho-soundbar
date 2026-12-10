# SoundBot Rust Backend — Agent Continuity Guide

This directory (`apps/server-rust/`) hosts the full Rust rewrite of the SoundBot backend (`apps/server/src/`).

## Non-Negotiable Rules

1. **Preserve 100% parity** with the TypeScript backend (`apps/server/src/`): HTTP routes, status codes, JSON `camelCase` contracts, cookies, JWT auth, WebSocket events, SQLite schema (`001`–`009`), TeamSpeak 6 voice + video/screen-share, audio/music, video/FFmpeg, and BitTorrent/DHT.
2. **Never modify or delete** the original TypeScript backend in `apps/server/src/`.
3. **Never use Node.js** as a runtime dependency of the Rust backend.
4. **Never add mocks, stubs, or TODOs** for required production functionality.
5. **Preserve all security protections**: SSRF, DNS rebinding, private/loopback/link-local IPv4/IPv6 blocking (including dynamic DHT/PEX/tracker destinations), path traversal, upload limits, credential redaction, and BEP 27 private torrent enforcement.
6. **Keep documentation updated** after every phase:
   - `docs/MIGRATION_STATUS.md`
   - `docs/FEATURE_PARITY.md`
   - `docs/TEST_PARITY.md`
   - `docs/BENCHMARKS.md`
7. **Mandatory Quality Gates** before completing any phase:
   - `cargo fmt --all -- --check`
   - `cargo clippy --all-targets --all-features -- -D warnings`
   - `cargo check --all-targets --all-features`
   - `cargo test --all-targets --all-features`
   - `cargo build --release --locked`

## Media Infrastructure Ownership

- Streamforge is the single source of truth for generic media infrastructure.
- The application must consume public Streamforge APIs instead of duplicating their implementation.
- Generic media capabilities missing from Streamforge must be implemented in Streamforge rather than permanently duplicated in the application.
- TeamSpeak-specific signaling and business rules must remain in the application.
- Direct dependencies on underlying media engines require explicit architectural justification.
- Legacy implementations must be removed after successful migration.
- Silent fallbacks to replaced implementations are prohibited.
- Media infrastructure changes must preserve existing behavior and security guarantees.
- Architectural boundary checks must pass in CI.
- Publishing a new Streamforge version requires explicit user authorization.

Migration status and temporary capability gaps are tracked in
`apps/server-rust/docs/MEDIA_INFRASTRUCTURE_AUDIT.md` (relative to the repository root).
Existing gaps are migration debt, not authorization to add parallel implementations.

## Observability and Error-Handling Policy

All backend features and refactors MUST follow these permanent observability rules:

1. **Structured logging (`tracing` + `tracing-subscriber`)**:
   - Preserve JSON formatting in production and use explicit module `target:` fields so log levels can be tuned per subsystem.
   - Standardize levels: `TRACE` (low-level detail), `DEBUG` (internal processing), `INFO` (lifecycle/key events), `WARN` (recoverable degradations), `ERROR` (critical component/operation failures).
   - Never log raw audio, full casual transcripts, secrets, tokens, passwords, or `.env` values.
   - Rate-limit or aggregate high-frequency audio/network events (never log every 20 ms voice packet in production).
2. **Native FFI safety & crash visibility**:
   - Always call `infrastructure::observability::flush_stdio()` immediately before native FFI calls (`whisper.cpp`, `ggml`, etc.) so pre-call diagnostics survive abrupt native signals (`SIGILL`, `SIGSEGV`, `SIGABRT`, `SIGKILL`).
   - Route native engine logs through `tracing` (`whisper_rs::install_logging_hooks()`).
   - Never build Docker/release images with host-specific `GGML_NATIVE=ON`; pin portable target flags (ARM64 Raspberry Pi 5 Cortex-A76: `GGML_NATIVE=OFF`, `GGML_CPU_ARM_ARCH=armv8.2-a+dotprod+fp16`).
3. **Global error handling & task supervision**:
   - Keep the global panic hook (`install_global_panic_hook`) and shutdown signal logging active in `main.rs`.
   - Wrap critical background Tokio tasks with `spawn_supervised_task` so panics or unexpected exits are logged with `JoinError` details.
   - Do not silently discard meaningful errors with `let _ = ...` or `.ok()` on persistence, audio/voice, or subprocess boundaries; log recoverable errors at `WARN` with context and correlation IDs.
4. **Honest engine lifecycle states**:
   - Differentiate `unavailable`, `installed`, `validated`, `loaded`, `operational`, and `failed` states; never report an STT/TTS engine as operational solely because a model file exists on disk.

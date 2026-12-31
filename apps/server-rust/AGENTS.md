# SoundBot Rust Backend — Agent Continuity Guide

This directory hosts the current Rust backend.

## Non-Negotiable Rules

1. **Preserve existing behavior and public contracts**: HTTP, WebSocket, authentication, SQLite, TeamSpeak, media and torrent security.
2. **Do not reintroduce the retired TypeScript backend.**
3. **Never use Node.js** as a runtime dependency of the Rust backend.
4. **Never add mocks, stubs, or TODOs** for required production functionality.
5. **Preserve all security protections**: SSRF, DNS rebinding, private/loopback/link-local IPv4/IPv6 blocking (including dynamic DHT/PEX/tracker destinations), path traversal, upload limits, credential redaction, and BEP 27 private torrent enforcement.
6. **Follow the root documentation policy.** Keep active requirements and unresolved gaps traceable; do not maintain historical migration reports after completion.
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

## Build Artifact and Storage Retention Rules

- Maintain `debug = "line-tables-only"` in `[profile.dev]` and `[profile.test]` (keeping `incremental = true` by default) to minimize DWARF bloat across `.rlib`, `.rcgu.o`, and integration test binaries without degrading backtraces or `cargo llvm-cov`.
- Do not modify `[profile.release]` (`lto = "thin"`, `codegen-units = 1`, `strip = "debuginfo"`) for local disk-saving experiments.
- Never execute bare `cargo clean` inside `apps/server-rust` (it would erase `target/voice-native`); use `cargo clean --profile dev`, `cargo clean --profile release`, `cargo clean --doc`, or the root `npm run storage:clean*` commands.
- After cleaning `debug` or `release`, regenerate `.cache/e2e-backend-manifest.json` via `npm run test:e2e:prepare` before running Playwright with `E2E_NO_CARGO_BUILD=1`.
- Never share a single `CARGO_TARGET_DIR` across worktrees with different revisions, toolchains, features, or concurrent builds unless explicitly isolated and synchronized.

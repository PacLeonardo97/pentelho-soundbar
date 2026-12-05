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

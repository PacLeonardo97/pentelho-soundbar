# Test Parity Matrix — TypeScript (110 scenarios) vs Rust

## Domain module decomposition — 2026-12-10

Auto-channel policy checks are integration tests in `tests/auto_channel.rs`. Bot identity regression coverage is registered in `tests/regression/mod.rs`; snapshot reconciliation and timer regressions remain unit tests physically located in `tests/regression/auto_channel/state.rs` so private state stays private. Voice integration scenarios are grouped under `tests/voice_triggers/`; the phonetic wake-word regression is registered in the permanent regression target. HTTP fixtures are shared. Existing test cases and assertions are preserved.

Validation: 144 Rust tests passed and 7 existing external-service tests remained ignored; Rust formatting, Clippy (`-D warnings`), all-target/all-feature check and locked release build passed on macOS ARM64. The 23 web tests, root typecheck, formatting and web build passed. Root lint still reports 64 errors and 4 warnings in existing third-party `.venv` JavaScript; lint excluding `.venv` passed. The 10 media-boundary checker tests passed. The approved harness update relocates frozen source fingerprints and the host-probe ownership path, preserving the existing boundary rules. The repository media-boundary gate passed, including Cargo metadata validation. Linux execution remains unverified.

## Streamforge ownership refactor — 2026-12-05

This is an incomplete architectural migration. The authoritative inventory,
compatibility classifications, current blockers and remaining implementations are
in [Media Infrastructure Audit](MEDIA_INFRASTRUCTURE_AUDIT.md).

The consumer now pins published `streamforge-rs =0.1.0`, disables default features,
and enables only `torrent`, `ffmpeg`, `rtp` and `webrtc`. The root `http` source
feature is not required by current application calls: `torrent::http` is provided
by `torrent`. WebRTC backend/RTC dependencies are test-only independent peers.
The obsolete standalone chunk cache and VP8 continuity implementation are removed;
portable torrent path validation delegates directly to Streamforge.

Existing queue/control, live pipe encoding, pacing, hardware validation and the
actual torrent session implementation remain pending capability work. Historical
claims of bounded torrent RAM and complete dynamic network filtering are not
certification of those properties. The architecture CI guard freezes documented
migration debt and rejects new detected violations; passing it does not mean the
migration is complete. Real TeamSpeak, long-running decoded A/V synchronization
and native hardware behavior require separate validation.

Total original TypeScript tests inventoried: **110 tests** across **32 test files** (`apps/server/tests/*.test.ts`).

| Original TS Test File        | Scenarios | Behavior Validated                                                                                                                                                | Rust Test Target                          | Status  |
| ---------------------------- | --------: | ----------------------------------------------------------------------------------------------------------------------------------------------------------------- | ----------------------------------------- | ------- |
| `audio-clock.test.ts`        |         3 | First-PCM wait, pause/stall resume, zero cumulative OS-timer drift                                                                                                | `tests/unit/audio_clock.rs`               | Pending |
| `audio-file.test.ts`         |         1 | Content-based audio format detection (magic bytes, not extension)                                                                                                 | `tests/integration/audio_file.rs`         | Pending |
| `auth.test.ts`               |         1 | HTTP login cookie/session, persistent `ADMIN_PASSWORD` update                                                                                                     | `tests/integration/auth.rs`               | Pending |
| `auto-channel.test.ts`       |        12 | Empty-channel timer, deterministic fullest-channel move, idle disconnect, reconnect backoff, ignored UIDs/channels, protected channels, manual disconnect         | `tests/unit/auto_channel.rs`              | Pending |
| `bot-avatar.test.ts`         |         3 | Bundled logo avatar, TS6 S3 upload vs classic upload                                                                                                              | `tests/integration/bot_avatar.rs`         | Pending |
| `chat-commands.test.ts`      |         2 | Prefix matching, custom subcommands & help listing                                                                                                                | `tests/unit/chat_commands.rs`             | Pending |
| `configuration.test.ts`      |         6 | Env validation, typed settings defaults, DB precedence, legacy rollback, feature flags, mock parity                                                               | `tests/unit/config.rs`                    | Pending |
| `docker-storage.test.ts`     |         2 | Entrypoint SQLite/media persistence across restarts, ownership repair & non-root drop                                                                             | `tests/e2e/docker_storage.rs`             | Pending |
| `history.test.ts`            |         2 | Unified sound/music/video history, YouTube & magnet source links                                                                                                  | `tests/integration/history.rs`            | Pending |
| `music.test.ts`              |         5 | Music URL parsing, SSRF host/port/cred rejection, migration, yt-dlp timeout & provider errors                                                                     | `tests/integration/music.rs`              | Pending |
| `pagination.test.ts`         |         2 | `page`/`limit` bounds, SQLite pagination >200 rows, deterministic ordering                                                                                        | `tests/unit/pagination.rs`                | Pending |
| `pcm-volume.test.ts`         |         2 | 20% PCM scaling without mutating original frame, 0% silence, 100% passthrough                                                                                     | `tests/unit/pcm_volume.rs`                | Pending |
| `playback-prebuffer.test.ts` |         2 | Pre-decoded next-track PCM handoff, stop/skip cancellation                                                                                                        | `tests/integration/playback.rs`           | Pending |
| `server-query.test.ts`       |         2 | Raw & SSH (10022) ServerQuery channel parsing & connection reuse                                                                                                  | `tests/integration/server_query.rs`       | Pending |
| `settings-api.test.ts`       |         1 | Auth-protected settings API, persistence, credential rejection                                                                                                    | `tests/integration/settings_api.rs`       | Pending |
| `storage-paths.test.ts`      |         2 | Relative `DATA_PATH` from any cwd, absolute overrides                                                                                                             | `tests/unit/storage_paths.rs`             | Pending |
| `swagger.test.ts`            |         1 | OpenAPI groups 100% of routes with examples                                                                                                                       | `tests/contract/openapi.rs`               | Pending |
| `torrent-api.test.ts`        |         1 | REST resolution, paginated file selection, queue without eager download                                                                                           | `tests/integration/torrent_api.rs`        | Pending |
| `torrent-discovery.test.ts`  |         8 | Base32/hex/trackerless magnets, SSRF guards, SQLite DHT persistence/pruning, Tixati independent boot, BEP 5 PORT, BEP 27 private torrents, all failure categories | `tests/integration/torrent_discovery.rs`  | Pending |
| `torrent-flow.test.ts`       |         5 | HTTP backpressure, seek prioritization, missing piece timeout, tight probe window, no critical-piece churn                                                        | `tests/integration/torrent_flow.rs`       | Pending |
| `torrent-poc.test.ts`        |         2 | Controlled swarm MP4 tail-index Range & LRU eviction, real E2E RTP stream & cleanup                                                                               | `tests/e2e/torrent_stream.rs`             | Pending |
| `torrent-resilience.test.ts` |         4 | 0-peer/incomplete registration, 15s non-fatal recovery watchdog, 0-speed buffered playback, DB hydration                                                          | `tests/integration/torrent_resilience.rs` | Pending |
| `torrent.test.ts`            |        10 | Magnet parsing, unsafe `xs`/`ws` discard, UDP tracker DNS pinning, path traversal, LRU cache, restart cleanup, multi-GB metadata                                  | `tests/security/torrent_security.rs`      | Pending |
| `unified-prefetch.test.ts`   |         3 | Cross-domain audio/video prefetch & head-change cancellation                                                                                                      | `tests/integration/prefetch.rs`           | Pending |
| `unified-queue.test.ts`      |         4 | Migration 008, unified queue CRUD/reorder/pagination, cross-domain handoff, mediaLock                                                                             | `tests/integration/unified_queue.rs`      | Pending |
| `video-library.test.ts`      |         2 | Local MP4 upload, thumbnail, pagination, edit/delete, upload with streaming disabled                                                                              | `tests/integration/video_library.rs`      | Pending |
| `video-player.test.ts`       |         6 | Queue advance, repeat modes, disconnected queue persistence, generic history, unavailable provider advance                                                        | `tests/integration/video_player.rs`       | Pending |
| `video-seek.test.ts`         |         3 | Forward/backward seek keeping WebRTC peer, VP8 PictureID continuity & wrap                                                                                        | `tests/integration/video_seek.rs`         | Pending |
| `video-seek-stream.test.ts`  |         1 | Forward/backward seek real stream continuity                                                                                                                      | `tests/e2e/video_seek_stream.rs`          | Pending |
| `video-webrtc.test.ts`       |         5 | Legacy identity compatibility, Opus+VP8 WebRTC real peer, volume+seek, dynamic volume, A/V sync <= 40ms                                                           | `tests/e2e/video_webrtc.rs`               | Pending |
| `voice-address.test.ts`      |         3 | IPv4/IPv6 voice address formatting & validation                                                                                                                   | `tests/unit/voice_address.rs`             | Pending |
| `youtube-video.test.ts`      |         5 | URL canonicalization, SSRF rejection, cached search, DRM/live rejection, cancellation                                                                             | `tests/integration/youtube_video.rs`      | Pending |

## Hardware Capabilities Registry

Fixtures cobrem inicialização/cache, snapshot incompleto, falha de detecção, rollback por trigger SQLite, atualização e preservação, JSON tipado, concorrência, encoder compilado sem driver, dependências ausentes, limites cgroup, timeout e saída de processos. Testes da política de vídeo cobrem VP8 obrigatório, fontes em pipe, encoder indisponível, bloqueio após falha e correspondência do codec de entrada ao decoder. Testes existentes de RTP e SDP continuam preservados; testes live exigem serviços externos e permanecem ignorados por suas condições originais.

## Rustls e handshake WebRTC

O teste de integração tests/webrtc_tls.rs inicia em processo sem CryptoProvider, constrói o publisher, verifica inicialização idempotente e concorrente, exercita o verifier Rustls usado pelo DTLS e completa a negociação ICE + DTLS entre peers locais sem STUN/TURN externo. Isso cobre a etapa de handshake que os testes anteriores de SDP/RTP não exercitavam.

## Controles reais de reprodução de vídeo

player_tests.rs valida os endpoints HTTP autenticados contra um pipeline FFmpeg real e um receptor WebRTC local: mede a energia do Opus decodificado para 100%, 25% e mute; verifica ausência de RTP e posição congelada no pause; seek durante pause preserva o estado; resume e seek para trás recuperam a região correta do áudio. Renomear a fonte aberta durante a mudança de volume prova que o vídeo não é reaberto. O teste também verifica continuidade RTP e permanência do peer. Há cobertura de seek até o fim, EOF natural, histórico concluído e comandos incompatíveis com estado idle.

## Local StreamForge consumer validation — 2026-12-04

The local full-feature streamforge-rs dependency now supplies bounded probing,
JPEG thumbnails, RTP continuity, WebRTC publishing and torrent HTTP Range serving.
Application protocol, queue, SQLite, controls, hardware and secure discovery stay
in SoundBot. Native Rust validation passed 93 tests; 7 existing live tests remain
opt-in. The library passed 46 tests and all 32 feature subsets. Security audits
and existing frontend lint findings still block release; real TeamSpeak and Docker
execution are not claimed. See [the complete local validation report (historical)](https://github.com/PacLeonardo97/pentelho-soundbar/blob/39578f2b153c00f36e2c43b0cdd67025f8889fa5/apps/server-rust/docs/STREAMFORGE_LOCAL.md)
for compatibility, measured resource use, exact commands and manual checks.

## 2026-12-05 local stage8 validation

The all-targets/all-features local consumer rerun passed 94 tests; seven existing
opt-in tests remained ignored and were not counted as passing. No public swarm or
live TeamSpeak test was executed. The initial full run failed the unchanged
managed_torrent_reader_serves_exact_ranges_and_joins_cleanup assertion once;
the rerun passed. This intermittent cleanup observation remains unexplained,
not fixed by a retry. The library gained a dedicated permanent cleanup regression.
Format/check/Clippy/release build passed. See exact commands and security failures
in [the validation record (historical)](https://github.com/PacLeonardo97/pentelho-soundbar/blob/39578f2b153c00f36e2c43b0cdd67025f8889fa5/apps/server-rust/docs/STREAMFORGE_STAGE8_LOCAL.md).

## Local security validation — 2026-12-08

Current all-target/all-feature suite:97 passed, seven existing live tests not
executed. Format, check, Clippy with denied warnings and release build passed.
New dedicated registered regression records vulnerable resolved backend versions;
its old-lock assertion failed before dependency changes. Crypto known-wire-value
and real Swagger asset/document tests supplement existing application scenarios.

## Production Ogg framing delegation — local checkout, 2026-12-08

The actual audio playback path now uses a thin application adapter over
`streamforge_rs::ffmpeg::ogg_opus::OggOpusReader`. Removed the duplicated
production page/lacing/header parser. The application still owns TeamSpeak raw
packet delivery and its current 20 ms scheduling; this is not a completed live
encoder/control migration. Coded packets remain unchanged; Ogg pre-skip/EOS trim
metadata is not automatically representable in the raw TeamSpeak transport.

The shared reader now validates CRC/headers/continuation and bounds packets/read
inactivity. Malformed/truncated input returns an error rather than clean EOF. The
old header-skipping scenario remains, with a valid CRC/header/Opus silence fixture
instead of the previous malformed synthetic stream. Added explicit corruption and
truncation assertions. Two parser adapter tests and15 real media/consumer tests
passed, including actual FFmpeg Opus, gain and two WebRTC viewers. One existing
live provider test in that subset was not executed. No performance/drift/soak
measurement was made for this change.

The architecture guard now rejects reintroduced Ogg capture/header framing in
production audio code, while permitting public library APIs and test fixtures.
The live-process debt entry remains: its fingerprint changed solely for the
fallible shared-parser constructor, after tests, without widening allowed rules.
Normal production manifests still name registry0.1.0; this local migration needs
the newer library checkout and remains blocked from shipping until distribution
and version review succeed. No production service, deployment or remote changed.

## Magnet delegation and obsolete metadata helpers — local, 2026-12-08

Production magnet parsing/canonicalization now delegates to public StreamForge
APIs; application fields and HTTP error adaptation remain. Removed independent
Base32/hash/percent-encoding helpers. Six torrent unit tests, five existing local
integration tests and the permanent ADS path regression pass; three existing live
swarm tests remain unexecuted. The existing literal canonical BTIH prefix assertion
first failed and then passed unchanged after the library's registered regression
and fix. Optional values and manually constructed hashes remain safely encoded.

A complete source/test/example search found no callers of the old metadata
validator or file helper. Removed those dead helpers and their three unused limit
constants instead of creating an unused replacement API. The obsolete parser debt
entry is removed only after delegation tests; actual direct-engine migration and
its separate debt remain BLOCKED. The old unused constants never established
application metadata admission bounds. Backend validation is separate and no
stronger security or resource guarantee is claimed. No performance measurement,
public swarm access, production deployment or publication was performed.

# Feature Parity Matrix — TypeScript vs Rust

## Domain module decomposition — 2026-12-10

Responsibility-based module extraction preserves public Rust paths, REST/WebSocket contracts and existing domain behavior. The hyphenated `auto-channel/` directory is mapped to the existing `auto_channel` module with `#[path]`. This is a structural refactor; no new feature or media capability is claimed.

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

| ID        | Module                            | TypeScript Reference                                                                                                                                           | Expected Behavior                                                                                                                                                                                                                              | Rust Implementation                                              | TS Tests                                                                                                                                           | Rust Tests | Impl Status | Validation Status | External Deps                 | Notes / Limitations                                    |
| --------- | --------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------------------------------------------- | -------------------------------------------------------------------------------------------------------------------------------------------------- | ---------- | ----------- | ----------------- | ----------------------------- | ------------------------------------------------------ |
| `CORE-01` | Config & Env                      | `src/config/env.ts`, `environment.ts`, `operational.ts`, `settings.ts`, `storage-paths.ts`                                                                     | Typed env parsing, `DATA_PATH` resolution, legacy migration, runtime settings persisted in SQLite without exposing secrets                                                                                                                     | `src/config/*`                                                   | `configuration.test.ts`, `storage-paths.test.ts`                                                                                                   | Pending    | Not Started | Pending           | —                             | —                                                      |
| `CORE-02` | SQLite & Migrations               | `src/infrastructure/database/connection.ts`, `migrations/001`–`009`                                                                                            | WAL mode, FK ON, busy_timeout 5000ms, idempotent migrations 1–9, startup interrupted-playback cleanup                                                                                                                                          | `src/infrastructure/db/*`                                        | `music.test.ts`, `unified-queue.test.ts`, `history.test.ts`                                                                                        | Pending    | Not Started | Pending           | `rusqlite`                    | Must open existing `soundbot.sqlite` non-destructively |
| `CORE-03` | Health & Ready                    | `src/app.ts`                                                                                                                                                   | `GET /api/health` (`{ok:true}`), `GET /api/ready` (`{ok:true, database:bool}`)                                                                                                                                                                 | `src/interfaces/http/health.rs`                                  | `swagger.test.ts`                                                                                                                                  | Pending    | Not Started | Pending           | —                             | —                                                      |
| `AUTH-01` | Auth & RBAC                       | `src/modules/auth/*`, `src/transports/http/auth-routes.ts`                                                                                                     | `POST /api/auth/login`, `POST /api/auth/logout`, `GET /api/auth/me`, HS256 JWT cookie & Bearer, admin RBAC on `PATCH /api/settings` & `/api/auto-channel/settings`                                                                             | `src/domain/auth/*`, `src/interfaces/http/auth.rs`               | `auth.test.ts`, `settings-api.test.ts`                                                                                                             | Pending    | Not Started | Pending           | `jsonwebtoken`                | Rate-limited login                                     |
| `WS-01`   | WebSocket Hub                     | `src/transports/websocket/hub.ts`, `routes.ts`                                                                                                                 | `GET /ws` authenticated, initial `bot.status` & `auto_channel.status`, broadcast `{type, payload, at}`, bounded backpressure, clean disconnect                                                                                                 | `src/interfaces/ws/*`                                            | Frontend WS tests                                                                                                                                  | Pending    | Not Started | Pending           | `axum::extract::ws`           | —                                                      |
| `DOC-01`  | OpenAPI / Swagger                 | `src/transports/http/openapi/*`                                                                                                                                | Swagger UI + OpenAPI spec grouping 100% of routes                                                                                                                                                                                              | `src/interfaces/http/openapi.rs`                                 | `swagger.test.ts`                                                                                                                                  | Pending    | Not Started | Pending           | `utoipa`                      | —                                                      |
| `TS-01`   | TeamSpeak Voice & Identity        | `src/modules/teamspeak/teamspeak.ts`, `honey-voice-client.ts`, `voice-address.ts`                                                                              | Persistent `bot.json` identity (security level >= 10), connect/disconnect/reconnect with exponential backoff, channel/user snapshot, join/leave, Opus voice send                                                                               | `src/infrastructure/teamspeak/*`                                 | `voice-address.test.ts`                                                                                                                            | Pending    | Not Started | Pending           | `tsclientlib` / `tsproto`     | Requires TS6 handshake verification                    |
| `TS-02`   | Bot Avatar                        | `src/modules/teamspeak/bot-avatar.ts`                                                                                                                          | Upload `bot-avatar.png` via TS6 S3 extension or classic FT, update `client_flag_avatar`                                                                                                                                                        | `src/infrastructure/teamspeak/avatar.rs`                         | `bot-avatar.test.ts`                                                                                                                               | Pending    | Not Started | Pending           | `reqwest`                     | —                                                      |
| `TS-03`   | Chat Commands                     | `src/modules/teamspeak/chat-commands.ts`, `chat-handler.ts`                                                                                                    | Prefix parsing, built-in & custom sound/music/video commands, chunked replies (900 chars)                                                                                                                                                      | `src/application/chat/*`                                         | `chat-commands.test.ts`                                                                                                                            | Pending    | Not Started | Pending           | —                             | —                                                      |
| `TS-04`   | Auto-Channel & ServerQuery        | `src/auto-channel.ts`                                                                                                                                          | SSH (10022) & Raw (10011) ServerQuery, empty-channel timer, fullest-channel move, ignored UIDs/channels, backoff                                                                                                                               | `src/application/auto_channel/*`                                 | `auto-channel.test.ts`, `server-query.test.ts`                                                                                                     | Pending    | Not Started | Pending           | `russh`                       | —                                                      |
| `SND-01`  | Soundboard & Commands             | `src/transports/http/soundboard-routes.ts`, `src/modules/soundboard/*`, `src/modules/audio/audio-file.ts`                                                      | CRUD `/api/sounds`, multipart upload with magic-byte validation, `/api/sounds/:id/stream`, CRUD `/api/commands`, `POST /api/commands/:id/execute`                                                                                              | `src/interfaces/http/soundboard.rs`                              | `audio-file.test.ts`                                                                                                                               | Pending    | Not Started | Pending           | `ffmpeg`                      | Scoped file path security                              |
| `AUD-01`  | Audio Pipeline & Playback         | `src/modules/audio/playback.ts`, `audio-clock.ts`, `audio-pipeline.ts`, `pcm-volume.ts`, `src/transports/http/audio-routes.ts`                                 | Drift-free 20ms clock, PCM volume, native Opus encoding, play/stop/skip/pause/resume/seek/shuffle/previous/repeat, pre-buffering                                                                                                               | `src/application/audio/*`                                        | `audio-clock.test.ts`, `pcm-volume.test.ts`, `playback-prebuffer.test.ts`                                                                          | Pending    | Not Started | Pending           | `ffmpeg`, `libopus`           | —                                                      |
| `MUS-01`  | Music Providers & Library         | `src/modules/music/*`, `src/transports/http/music-routes.ts`                                                                                                   | YouTube/Spotify/yt-dlp search/resolve/import, URL SSRF guards, playlists, favorites, music history, queue                                                                                                                                      | `src/application/music/*`                                        | `music.test.ts`                                                                                                                                    | Pending    | Not Started | Pending           | `yt-dlp`, `reqwest`           | —                                                      |
| `QUE-01`  | Unified Queue & Prefetch          | `src/modules/queue/*`, `src/transports/http/queue-routes.ts`                                                                                                   | Paginated `GET /api/queue`, reorder, shuffle, delete, clear, cross-domain audio/video transitions, head-item prefetch                                                                                                                          | `src/application/queue/*`                                        | `unified-queue.test.ts`, `unified-prefetch.test.ts`                                                                                                | Pending    | Not Started | Pending           | —                             | —                                                      |
| `HIS-01`  | Unified History & Pagination      | `src/modules/history/*`, `src/shared/pagination-handler.ts`, `src/transports/http/history-routes.ts`                                                           | Paginated `GET /api/history` (`played_at DESC, id DESC, kind ASC`), YouTube/magnet link enrichment, strict `page`/`limit` validation                                                                                                           | `src/application/history/*`, `src/shared/pagination.rs`          | `history.test.ts`, `pagination.test.ts`                                                                                                            | Pending    | Not Started | Pending           | —                             | —                                                      |
| `EVT-01`  | Events & Settings API             | `src/transports/http/events-routes.ts`, `settings-routes.ts`                                                                                                   | CRUD `/api/events`, `GET/PATCH /api/settings`, `GET/PATCH /api/auto-channel/settings`, `GET /api/auto-channel/status`                                                                                                                          | `src/interfaces/http/events.rs`, `settings.rs`                   | `settings-api.test.ts`                                                                                                                             | Pending    | Not Started | Pending           | —                             | —                                                      |
| `VID-01`  | Local Video Library & YouTube     | `src/modules/video/providers/local-video-provider.ts`, `youtube-video-provider.ts`, `services/video-library-service.ts`                                        | Local upload, `ffprobe`, JPEG thumbnail, CRUD `/api/videos`, YouTube search/resolve with SSRF & DRM rejection                                                                                                                                  | `src/application/video/*`                                        | `video-library.test.ts`, `youtube-video.test.ts`                                                                                                   | Pending    | Not Started | Pending           | `ffmpeg`, `ffprobe`, `yt-dlp` | —                                                      |
| `VID-02`  | Video Streaming, RTP & TS6 WebRTC | `src/modules/video/services/video-stream-service.ts`, `video-rtp-source.ts`, `video-rtp-continuity.ts`, `video-vp8-continuity.ts`, `video-playback-service.ts` | FFmpeg VP8 (24fps, 720p) + Opus, RTP/VP8 PictureID continuity across seek, A/V sync (`<= 40ms`), TS6 stream signaling + `webrtc-rs` viewers (max 8)                                                                                            | `src/application/video/stream.rs`, `src/infrastructure/webrtc/*` | `video-player.test.ts`, `video-seek.test.ts`, `video-seek-stream.test.ts`, `video-webrtc.test.ts`                                                  | Pending    | Not Started | Pending           | `ffmpeg`, `webrtc`            | Critical TS6 parity target                             |
| `TOR-01`  | Torrent Engine, DHT & Resilience  | `src/modules/video/torrent/*`                                                                                                                                  | Magnet validation (hex/Base32, trackerless), SQLite persistent DHT (Tixati strategy), PEX, trackers, opportunistic non-blocking registration, 15s inactivity watchdog, bounded LRU RAM cache (512 MB), HTTP Range seek, SSRF/private-IP guards | `src/infrastructure/torrent/*`                                   | `torrent.test.ts`, `torrent-api.test.ts`, `torrent-discovery.test.ts`, `torrent-flow.test.ts`, `torrent-poc.test.ts`, `torrent-resilience.test.ts` | Pending    | Not Started | Pending           | `librqbit`                    | Zero permanent video disk writes                       |
| `OPS-01`  | Docker & Entrypoint               | `apps/server/Dockerfile`, `docker-entrypoint.sh`, `docker-compose.yml`                                                                                         | Multi-stage ARM64/AMD64 Rust image, non-root user, FFmpeg/FFprobe/yt-dlp, volume ownership, healthcheck, rollback                                                                                                                              | `server-rust/Dockerfile`, `docker-compose.rust.yml`              | `docker-storage.test.ts`                                                                                                                           | Pending    | Not Started | Pending           | Docker                        | —                                                      |

## Hardware Capabilities Registry

O registry amplia a infraestrutura Rust sem alterar contratos HTTP/WebSocket, codecs negociados, migrations TypeScript ou configurações operacionais. O snapshot é uma tabela genérica nova; as versões 001–009 permanecem compatíveis.

## Rustls e handshake WebRTC

A correção seleciona um provedor criptográfico explícito sem mudar SDP, VP8/Opus, autenticação ou verificações de certificados. Um provedor já configurado por uma aplicação que incorpora o backend é preservado.

## Controles reais de reprodução de vídeo

Pause encerra o segmento de mídia e congela a posição; resume retoma a partir desse ponto sem reconstruir peers/tracks WebRTC. Seek reinicia somente o segmento FFmpeg e mantém sequência, timestamps, SSRC e PictureID VP8 via VideoRtpContinuity. O volume usa ganho sobre PCM s16le antes de Opus, sem reiniciar/reabrir a fonte de vídeo. A posição vem do RTP de vídeo efetivamente encaminhado, não do tempo de vida do processo. Eventos video:state, video:progress, video:paused e video:resumed mantêm o frontend sincronizado.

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

Existing metadata/JPEG/PCM/transcoding, two-viewer A/V, progressive local torrent,
Range/seek and cleanup scenarios passed against the local library. Application
queue/history, provider resolution and TeamSpeak signaling remain application-owned.
No feature-parity claim is made for newly added library hardware/controller/Opus
APIs until their production adapters replace the corresponding legacy paths.
See [the current validation record (historical)](https://github.com/PacLeonardo97/pentelho-soundbar/blob/39578f2b153c00f36e2c43b0cdd67025f8889fa5/apps/server-rust/docs/STREAMFORGE_STAGE8_LOCAL.md).

## Security upgrade compatibility — 2026-12-08

P2560.14, curve25519-dalek5.1, rusqlite0.41.1, utoipa6 and Swagger UI10.0.2
compile against the current application. Known scalar identity, ECDH and signature
checks plus real Swagger HTML/JavaScript/CSS/OpenAPI endpoint tests pass. Existing
TeamSpeak protocol fixtures pass; no live server validation is claimed.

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

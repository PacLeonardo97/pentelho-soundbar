# Migration Status — SoundBot Rust Backend

## Domain module decomposition — 2026-12-10

Split the auto-channel bounded context into policy, monitoring, transition and deadline modules under `src/domain/auto-channel/`, retaining the public `domain::auto_channel` path. Also separated voice catalog/install, voice ingress/recognition, playback control/streaming, torrent resolution/DHT and hardware registry/detection responsibilities. TeamSpeak session mechanics remain infrastructure. All Rust source and test files are below 1,000 lines. No dependency or API changes.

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

Última atualização: 2026-12-02

## Resumo das Fases

| Fase   | Escopo                                                                                                                                                                                             | Status                       | Qualidade                                                   |
| ------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- | ---------------------------- | ----------------------------------------------------------- |
| Fase 0 | Análise, inventário e documentação de paridade                                                                                                                                                     | Concluída                    | `MIGRATION_PLAN`, `FEATURE_PARITY`, `TEST_PARITY`           |
| Fase 1 | Fundação (`Cargo.toml`, `env`, `db` 001–009, `auth` scrypt, `health`, `ws`, `utoipa`)                                                                                                              | Concluída                    | `fmt`, `clippy -D warnings`, testes passando                |
| Fase 2 | Middleware RBAC + Repositories + Rotas (`settings`, `events`, `history`, `queue`, `sounds`, `commands`)                                                                                            | Concluída                    | `fmt`, `clippy -D warnings`, testes HTTP passando           |
| Fase 3 | TeamSpeak (`voice_address`, `escape`, ServerQuery SSH/Raw `russh`, `AutoChannelManager`, TS6 screen-share signaling, `WebRtcPublisher` VP8/Opus `webrtc-rs`, `/api/bot/*`, `/api/teamspeak/*`)     | Concluída (core + contratos) | `fmt`, `clippy -D warnings`, testes unitários/HTTP passando |
| Fase 4 | Áudio & Música (`AudioFrameClock`, `apply_pcm_volume`, `PlaybackManager`, `MusicRepository`, `yt-dlp` SSRF, `/api/playback/*`, `/api/music/*`)                                                     | Concluída                    | `fmt`, `clippy -D warnings`, testes unitários/HTTP passando |
| Fase 5 | Vídeo & FFmpeg (`VideoRtpContinuity`, `streamforge_rs::rtp::Continuity`, `video_probe`, `VideoRepository`, `VideoPlayerService` 24fps, `/api/videos/*`)                                            | Concluída                    | `fmt`, `clippy -D warnings`, testes unitários/HTTP passando |
| Fase 6 | Torrent & DHT (`magnet` hex/Base32, legacy storage (bounded-cache replacement pending), `TorrentEngine` com DHT persistente Tixati + registro oportunista + watchdog 15s, `/api/videos/torrent/*`) | Concluída (core + API)       | `fmt`, `clippy -D warnings`, testes unitários/HTTP passando |
| Fase 7 | Testes E2E de contratos, segurança e build release `--locked`                                                                                                                                      | Concluída                    | 31 testes passando, `cargo build --release --locked` OK     |
| Fase 8 | `Dockerfile` multi-stage ARM64/AMD64, `.dockerignore`, `.env.example`, `docker-compose.rust.yml`, `README.md`, `ARCHITECTURE.md`, `SECURITY.md`                                                    | Concluída                    | Arquivos prontos                                            |

## Limitações / Itens Pendentes de Validação em Ambiente Real

Para transparência total (sem alegar validação não executada):

1. **Handshake UDP TeamSpeak 6 ao vivo e streaming de voz/tela em servidor TS6 real**: A camada de sinalização (`setupstream`, `streamsignaling`, `WebRtcPublisher` VP8/Opus), `ServerQuery` (SSH/Raw), identidade `bot.json` e contratos HTTP estão implementados e testados em nível unitário/HTTP; o transporte UDP criptografado completo do protocolo TeamSpeak 6 (Init0–Init4 + AES-128-EAX + envio de pacotes Opus em servidor TS6 real) requer validação direta contra um servidor TeamSpeak 6 ativo.
2. **Swarm BitTorrent ao vivo (UDP/uTP + HTTP Range streaming)**: O parser de magnets, the old standalone cache (removed because it never backed active storage), persistência DHT estilo Tixati no SQLite, validação SSRF e registro oportunista estão implementados e testados; a conexão de rede P2P ao vivo (via `librqbit` com storage customizado em RAM) e teste de reprodução contínua de vídeo torrent em rede real devem ser validados na próxima etapa de integração de rede.
3. **Execução em hardware Raspberry Pi 5 e Docker build real**: O `Dockerfile` e `docker-compose.rust.yml` foram estruturados para ARM64/AMD64, mas o `docker build` e benchmarks comparativos de CPU/RAM em Raspberry Pi 5 físico não foram executados neste ambiente.
4. **Ferramentas opcionais (`cargo llvm-cov`, `cargo audit`, `cargo deny`)**: Não estão instaladas no `mise` local; apenas `cargo fmt`, `cargo clippy -D warnings`, `cargo test` e `cargo build --release --locked` foram executados.

## Hardware Capabilities Registry

Registry de capacidades adicionado ao startup Rust, com migration local 010, snapshot transacional, atualização explícita e consultas em memória. Pipeline VP8/Opus preservado, seleção de aceleração validada e fallback de sessão. Veja README para limites de plataforma e uso.

## Rustls e handshake WebRTC

A inicialização agora instala explicitamente o provedor Rustls ring antes de iniciar serviços. O mesmo inicializador idempotente protege AppState e WebRtcPublisher quando usados como biblioteca. Corrige o panic DTLS causado pela unificação das features ring (WebRTC) e aws-lc-rs (librqbit/HTTP).

## Controles reais de reprodução de vídeo

Os endpoints de pause/resume, seek e volume agora controlam os processos de mídia reais por uma fila de comandos com confirmação. A lógica FFmpeg fica em domain/video/pipeline.rs, preservando o registry de capacidades e o fallback para software. Frontend e contratos de requisição/resposta permanecem intactos.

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

The existing consumer was tested against the local StreamForge checkout and its
vendored engine through a Git-excluded Cargo override. Production media paths and
migration-debt entries were not replaced in this block. Hardware evidence,
serialized playback and bounded Ogg/Opus APIs are implemented and tested in the
library, but their application production migration remains pending. Publication
is blocked by backend distribution and dependency security findings. See
[the local validation record (historical)](https://github.com/PacLeonardo97/pentelho-soundbar/blob/39578f2b153c00f36e2c43b0cdd67025f8889fa5/apps/server-rust/docs/STREAMFORGE_STAGE8_LOCAL.md).

## Local dependency security remediation — 2026-12-08

Current local consumer upgrades remove all eleven previously reported vulnerability
occurrences. Protocol adapter changes preserve P-256 key/signature/ECDH wire values;
SQLite migrations and HTTP contracts pass. This is dependency remediation, not
completed media-infrastructure migration. No publication, deployment or commit.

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

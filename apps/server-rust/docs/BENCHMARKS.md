# Benchmarks

## Domain module decomposition — 2026-12-10

No benchmark or performance improvement is claimed for this structural extraction. Runtime algorithms, timer behavior, synchronization and buffering remain unchanged. Hardware and live TeamSpeak validation are outside this refactor.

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

## Hardware Capabilities Registry

O startup registra `elapsed_ms` da detecção. Cada processo tem timeout de cinco segundos e limite de 1 MiB por stream. A concorrência de sondagens é um processo; encoders recebem limite de threads e filtros, além de parâmetros específicos para pools x265/SVT-AV1. A latência total depende do FFmpeg instalado e do número de recursos compilados.

Startups com snapshot completo não executam detectores. Consultas de runtime usam o snapshot imutável em memória. Não foram medidos ganhos de throughput nem consumo de GPU; não há alegação de benchmark de hardware. Medições no Raspberry Pi/Linux e Windows ainda precisam ser realizadas nesses ambientes.

## Rustls e handshake WebRTC

A seleção do provedor é feita na inicialização; chamadas posteriores consultam o provedor instalado e não o substituem. Não foram medidos ganhos de desempenho criptográfico. O teste de regressão usa somente peers locais e não depende de FFmpeg ou serviços externos.

## Controles reais de reprodução de vídeo

O pipeline de vídeo fornece PCM estéreo de 48 kHz em frames de 20 ms (3840 bytes). O ganho é aplicado em memória, e um processo FFmpeg adicional codifica Opus com uma thread; o processo que lê/decodifica o vídeo permanece aberto durante mudanças de volume. Pause/resume e seek substituem o segmento de mídia, preservando a conexão WebRTC e os limites de threads existentes. Não foram medidos throughput, latência de retomada ou consumo em Raspberry Pi; o teste de áudio verifica efeito funcional, não um benchmark de capacidade.

## Local StreamForge consumer validation — 2026-12-04

The local full-feature streamforge-rs dependency now supplies bounded probing,
JPEG thumbnails, RTP continuity, WebRTC publishing and torrent HTTP Range serving.
Application protocol, queue, SQLite, controls, hardware and secure discovery stay
in SoundBot. Native Rust validation passed 93 tests; 7 existing live tests remain
opt-in. The library passed 46 tests and all 32 feature subsets. Security audits
and existing frontend lint findings still block release; real TeamSpeak and Docker
execution are not claimed. See [the complete local validation report](STREAMFORGE_LOCAL.md)
for compatibility, measured resource use, exact commands and manual checks.

## 2026-12-05 local stage8 validation

The isolated local runner reported startup_ms=1579 and answered /api/health.
A single idle macOS ARM64 snapshot at process age 49 seconds measured 25,040 KiB
RSS, ps CPU 0.0%, no direct child processes and one network descriptor. These are
one idle observation, not peak RSS, workload CPU, a baseline comparison or a soak
result. The owned runner was stopped and the loopback health connection then
failed as expected. No playback latency, seek latency or multi-hour benchmark was
measured in this block. See [measurement scope](STREAMFORGE_STAGE8_LOCAL.md).

## Security remediation validation — 2026-12-08

The dependency-upgrade block passed compilation,97 tests and release build. No
new CPU/RSS/latency/drift/soak benchmark was run for that block. Earlier measurements
remain historical and are not evidence of equivalent performance after upgrades.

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

# Benchmarks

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

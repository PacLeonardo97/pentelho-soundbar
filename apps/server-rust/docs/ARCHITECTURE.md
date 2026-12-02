# Arquitetura — SoundBot Rust Backend

## Camadas

```text
apps/server-rust/src/
├── app/                 # Composição de AppState, Router Axum, Swagger/OpenAPI (utoipa)
├── config/              # Variáveis de ambiente, constantes operacionais, ApplicationSettings
├── domain/              # Lógica de negócio pura
│   ├── auth.rs          # Scrypt (compatível Node.js N=16384,r=8,p=1,dkLen=64) + sessões sid
│   ├── auto_channel.rs  # Máquina de estados AutoChannelManager + seleção de canal
│   ├── commands.rs      # Normalização/validação de triggers e parser de comandos de chat
│   ├── audio/           # AudioFrameClock (20ms), apply_pcm_volume, PlaybackManager
│   ├── video/           # VideoRtpContinuity, VideoVp8Continuity (RFC 7741), VideoPlayerService
│   └── torrent/         # Magnet parser, BoundedChunkStore (512MB LRU), TorrentEngine + DHT
├── infrastructure/      # Adaptadores externos e persistência
│   ├── db.rs            # SQLite (rusqlite bundled, WAL, FK ON, migrations 001..009)
│   ├── audio_probe.rs   # FFprobe assíncrono (timeout 15s, kill_on_drop)
│   ├── video_probe.rs   # FFprobe/FFmpeg thumbnail assíncrono (kill_on_drop)
│   ├── music_provider.rs# yt-dlp + allowlist SSRF (YouTube / YouTube Music / Spotify)
│   ├── repositories/    # settings, events, history, queue, soundboard, music, video, dht
│   └── teamspeak/       # voice_address, escape, ServerQuery (SSH russh + Raw TCP),
│                        # TS6 screen-share signaling, WebRtcPublisher (webrtc-rs VP8/Opus)
├── interfaces/          # Transportes externos
│   ├── http/            # Axum handlers + middleware RBAC + OpenAPI
│   └── ws.rs            # Hub WebSocket autenticado (broadcast bounded)
└── shared/              # AppError, Pagination, segurança (is_public_ip, assert_scoped_path)
```

## Decisões Arquiteturais Principais

1. **Zero `unsafe` no código da aplicação**: `#![deny(unsafe_code)]` via `Cargo.toml`.
2. **Compatibilidade total com SQLite existente**: As mesmas 9 migrations (`apps/server/migrations/001`–`009`) são embarcadas via `include_str!` e aplicadas idempotentemente com `WAL`, `foreign_keys = ON` e `busy_timeout = 5000`.
3. **Sem escrita permanente de vídeo torrent em disco**: `BoundedChunkStore` aplica teto rígido em RAM (`512 MB`) com evicção LRU protegendo a janela ativa de reprodução.
4. **Vídeo a 24 fps por padrão**: `VIDEO_DEFAULT_FPS = 24` (`1280x720`, `2000 kbps`, VP8 90 kHz PT 96 + Opus 48 kHz PT 111), com continuidade RTP/VP8 (`PictureID`) em seek.
5. **Persistência DHT estilo Tixati**: Tabela `dht_nodes` restaurada no startup com validação estrita de IP público (`is_public_ip`), descarte de nós expirados/falhos e fallback para bootstrap público.

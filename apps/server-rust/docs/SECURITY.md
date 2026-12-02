# Segurança — SoundBot Rust Backend

## Controles Implementados

1. **Autenticação & RBAC (`src/domain/auth.rs`, `src/interfaces/http/middleware.rs`)**
   - Hash de senha compatível com Node.js (`scrypt` `N=16384, r=8, p=1, dkLen=64`) e verificação em tempo constante (`subtle::ConstantTimeEq`).
   - Cookies `sid` com `HttpOnly`, `SameSite=Lax` e `Secure` configurável (`COOKIE_SECURE`).
   - Todas as rotas `/api/*` (exceto `/api/health`, `/api/ready`, `/api/auth/login`) exigem sessão válida.
   - `PATCH /api/settings` e `PATCH /api/auto-channel/settings` exigem `role == "admin"` (HTTP `403`).
   - Em `NODE_ENV=production`, `ADMIN_PASSWORD` e `JWT_SECRET` são obrigatórios.

2. **Proteção contra SSRF e Endereços Privados (`src/shared/security.rs`, `src/domain/torrent/engine.rs`, `src/infrastructure/music_provider.rs`)**
   - `is_public_ip` bloqueia IPv4/IPv6 loopback, RFC1918, link-local (`169.254.0.0/16`, `fe80::/10`), CGNAT (`100.64.0.0/10`), ULA (`fc00::/7`), multicast, broadcast e IPv4-mapped IPv6 (`::ffff:127.0.0.1`).
   - Todos os nós DHT restaurados do SQLite ou descobertos dinamicamente passam por `is_valid_dht_node` antes de serem aceitos ou persistidos.
   - URLs de música exigem `https://`, rejeitam credenciais embutidas (`user@host`) e aplicam allowlist estrita de domínios (`youtube.com`, `music.youtube.com`, `youtu.be`, `open.spotify.com`).

3. **Proteção contra Path Traversal (`src/shared/security.rs`, `src/domain/torrent/magnet.rs`)**
   - `assert_scoped_path` valida que todo acesso a arquivos de som, vídeo e thumbnail permanece estritamente dentro do diretório autorizado.
   - `safe_torrent_path` bloqueia `..`, caminhos absolutos, letras de unidade (`C:\`) e bytes nulos nos metadados de torrents.

4. **Isolamento de Subprocessos e Contêiner**
   - `ffprobe`, `ffmpeg` e `yt-dlp` são invocados com argumentos literais (sem shell), timeouts explícitos e `kill_on_drop(true)`.
   - `bot.json` é gravado com permissão `0600` em sistemas Unix.
   - O `Dockerfile` executa o binário como usuário não-root `soundbot` e `docker-compose.rust.yml` aplica `no-new-privileges:true`.

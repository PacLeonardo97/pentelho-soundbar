# SoundBot — Bot de Áudio, Música e Vídeo para TeamSpeak 6

**SoundBot** é um bot open-source de mídia com painel web em tempo real para servidores **TeamSpeak 6** (e TeamSpeak 3). Ele se conecta diretamente ao seu servidor como um cliente nativo de voz e vídeo, permitindo reproduzir efeitos sonoros, músicas e transmissões de vídeo (arquivos locais, YouTube e **Torrent sob demanda**) nos canais de voz — controlado pelo navegador ou por comandos no chat do TeamSpeak.

---

## O que o projeto faz

- **Soundboard e comandos personalizados:** envie arquivos `.mp3`, `.ogg`, `.wav`, `.flac` ou `.m4a`, ajuste o volume individual e associe gatilhos no chat do TeamSpeak (ex.: `!pentelho risada`) com cooldown configurável.
- **Music Player:** pesquise e toque músicas e playlists do YouTube e YouTube Music, consulte metadados do Spotify, gerencie favoritos, playlists, volume independente, pausa e controle de fila.
- **Transmissão de vídeo (Screen Sharing via WebRTC no TeamSpeak 6):** transmita vídeos para o canal de voz a partir de:
  - biblioteca local (upload pelo painel com geração automática de thumbnail);
  - links ou pesquisas do YouTube;
  - **Magnet Links (BitTorrent / DHT)** com resolução de metadados (incluindo magnets Base32 sem trackers), seleção de arquivo em torrents multi-arquivo e streaming HTTP Range sob demanda.
- **Fila unificada com pré-carregamento (prefetch) e telemetria ao vivo:** sons, músicas e vídeos compartilham a mesma fila de reprodução (com drag-and-drop, shuffle e repetição). Enquanto uma mídia toca, o primeiro item da fila já é pré-carregado em segundo plano — exibindo no painel web peers, velocidade, recebido, buffer, cache, temporário e status do swarm (para torrents) ou progresso de buffer (para vídeos/músicas).
- **Gerenciamento automático de canais (Auto-Channel):** monitora os canais via ServerQuery, move o bot automaticamente para o canal com mais usuários, respeita canal fixado manualmente pelo painel enquanto houver usuários nele e desconecta após 5 minutos somente quando o servidor inteiro fica vazio.
- **Avatar do bot configurável:** publica automaticamente o avatar do bot no TeamSpeak ao conectar (com suporte a S3 do TeamSpeak 6 e fallback clássico via File Transfer TCP) e permite trocar ou restaurar a imagem padrão diretamente em `/settings`.
- **Painel web em tempo real:** dashboard de controle, histórico unificado paginado, telemetria em tempo real via WebSocket, documentação interativa OpenAPI/Swagger em `/docs` e página de **Configurações** sem precisar reiniciar o servidor.

---

## Como o projeto foi feito e como funciona

### Arquitetura e Stack

```text
.
├── apps/
│   ├── server-rust/   # Backend principal em Rust (Axum + Tokio + SQLite + WebRTC + BitTorrent)
│   └── web/           # Painel web em React + Vite + Tailwind CSS
├── packages/
│   ├── shared/        # Contratos TypeScript compartilhados
│   └── code-style/    # Configuração compartilhada de ESLint, Prettier e TypeScript
├── docker-compose.yml # Orquestração de produção (backend Rust + frontend Nginx)
└── package.json       # Workspaces npm do frontend e pacotes compartilhados
```

#### Backend (`apps/server-rust`) — Rust

- **HTTP, WebSocket e OpenAPI:** `axum`, `tokio`, `tower-http`, `utoipa` e Swagger UI (`/docs`).
- **Banco de dados:** SQLite embarcado (`rusqlite` em modo WAL) com migrações SQL compiladas no binário (`apps/server-rust/migrations/`).
- **Protocolo TeamSpeak nativo:** cliente UDP próprio em Rust com criptografia AES-128-EAX / P-256, envio de frames Opus (20 ms), chat, ServerQuery (SSH via `russh` ou TCP raw), sinalização de screen sharing do TeamSpeak 6 (`setupstream` / `respondjoinstreamrequest` / `streamsignaling`) e upload de avatar (TS6 S3 e `ftinitupload` clássico).
- **Pipeline de Áudio e Vídeo:** `yt-dlp` + `ffmpeg`/`ffprobe` com detecção automática de capacidades de hardware, encoding VP8 (PT 96) + Opus (PT 111) e publicação WebRTC multi-espectador via `webrtc-rs`.
- **BitTorrent & DHT:** `librqbit` com tabela de roteamento DHT persistida no SQLite (`dht_nodes`) combinada aos roteadores DHT públicos padrão e servidor local HTTP Range para streaming direto no `ffmpeg`.
- **Prefetch em segundo plano:** serviço dedicado (`MediaPrefetchService`) que pré-aquece apenas o próximo item da fila sem competir com a mídia ativa, transmitindo telemetria ao vivo pelo evento WebSocket `prefetch.status`.

#### Frontend (`apps/web`) — React + TypeScript

- **UI e estado:** React 19, TypeScript, Vite, Tailwind CSS, TanStack Query (estado remoto), TanStack Form + Zod (formulários e validação) e Zustand (stores isoladas para eventos de alta frequência como progresso, métricas de torrent e prefetch).
- **Tempo real:** conexão WebSocket única (`/ws`) que sincroniza estado inicial (`bot.status`, `auto_channel.status`, `video:state`, `prefetch.status`) e distribui atualizações granulares sem causar recarregamentos ou flicker na interface.

---

## Configuração do `.env`

O projeto separa **infraestrutura e credenciais** (arquivo `.env`) de **preferências administrativas** (salvas no SQLite e editáveis pela página **Configurações** do painel, como nome do bot, canal padrão, prefixo, volumes, avatar e módulos habilitados).

Crie o arquivo `.env` na raiz do repositório:

```bash
cp .env.example .env
```

### 1. Execução

| Variável      | Obrigatória | Padrão              | Descrição                                                                                                      |
| ------------- | ----------- | ------------------- | -------------------------------------------------------------------------------------------------------------- |
| `NODE_ENV`    | Não         | `development`       | Use `production` no Docker/servidor e `development` localmente. Em `production`, senha e JWT são obrigatórios. |
| `SERVER_PORT` | Não         | `3030`              | Porta HTTP interna do backend Rust.                                                                            |
| `TZ`          | Não         | `America/Sao_Paulo` | Fuso horário no formato IANA (ex.: `America/Sao_Paulo`, `UTC`).                                                |
| `LOG_LEVEL`   | Não         | `info`              | Nível de logs estruturados JSON (`error`, `warn`, `info`, `debug`, `trace`).                                   |

### 2. Painel Web e Rede

| Variável           | Obrigatória | Padrão      | Descrição                                                                                         |
| ------------------ | ----------- | ----------- | ------------------------------------------------------------------------------------------------- |
| `WEB_PORT`         | Não         | `8080`      | Porta HTTP onde o painel web será publicado pelo Docker Compose.                                  |
| `WEB_BIND_ADDRESS` | Não         | `127.0.0.1` | IP da interface do host (`127.0.0.1` local, `0.0.0.0` toda a rede ou IP específico da LAN / VPN). |

### 3. Autenticação e Segurança

| Variável         | Obrigatória        | Padrão  | Descrição                                                                                |
| ---------------- | ------------------ | ------- | ---------------------------------------------------------------------------------------- |
| `ADMIN_USERNAME` | Não                | `admin` | Usuário administrador do painel web.                                                     |
| `ADMIN_PASSWORD` | **Sim (produção)** | —       | Senha forte para login no painel. Sincronizada no banco a cada inicialização do backend. |
| `JWT_SECRET`     | **Sim (produção)** | —       | Segredo aleatório para assinatura de cookies de sessão. Gere com `openssl rand -hex 32`. |
| `COOKIE_SECURE`  | Não                | `false` | Deixe `false` para HTTP local/LAN; use `true` somente atrás de um proxy reverso HTTPS.   |

### 4. Conexão de Voz — TeamSpeak 6

| Variável              | Obrigatória | Padrão | Descrição                                                                                  |
| --------------------- | ----------- | ------ | ------------------------------------------------------------------------------------------ |
| `TS_HOST`             | **Sim**     | —      | IP, domínio ou nome do container do servidor TeamSpeak 6 (sem `ts3server://` ou `:porta`). |
| `TS_PORT`             | Não         | `9987` | Porta UDP de voz do servidor TeamSpeak.                                                    |
| `TS_PASSWORD`         | Se houver   | —      | Senha de entrada do servidor TeamSpeak.                                                    |
| `TS_CHANNEL_PASSWORD` | Se houver   | —      | Senha do canal inicial configurado no painel (`channel`).                                  |

> **Permissões no TeamSpeak 6:** garanta que a identidade do bot tenha permissões para entrar nos canais, falar, listar usuários e enviar avatar (`i_channel_join_power`, `i_client_talk_power`, `i_channel_subscribe_power`, `i_client_max_avatar_filesize`). A identidade é salva em `apps/server-rust/data/identity/bot.json` — faça backup dessa pasta para manter as permissões do bot.

### 5. ServerQuery (Opcional — para Auto-Channel)

| Variável                    | Obrigatória | Padrão             | Descrição                                                                                  |
| --------------------------- | ----------- | ------------------ | ------------------------------------------------------------------------------------------ |
| `TS_QUERY_HOST`             | Não         | Valor de `TS_HOST` | Host do ServerQuery. Deixe vazio para reutilizar `TS_HOST`.                                |
| `TS_QUERY_PROTOCOL`         | Não         | `ssh`              | Protocolo: `ssh` (recomendado) ou `raw` (TCP texto puro).                                  |
| `TS_QUERY_PORT`             | Não         | `10022` / `10011`  | Porta do ServerQuery (`10022` para `ssh`; `10011` para `raw`).                             |
| `TS_QUERY_SERVER_ID`        | Não         | `1`                | ID do virtual server no TeamSpeak (normalmente `1`).                                       |
| `TS_QUERY_USER`             | Se usar     | —                  | Usuário ServerQuery (ex.: `serveradmin` ou login criado em **Tools → ServerQuery Login**). |
| `TS_QUERY_PASSWORD`         | Se usar     | —                  | Senha do usuário ServerQuery.                                                              |
| `TS_QUERY_HOST_FINGERPRINT` | Opcional    | —                  | Fingerprint SHA-256 do host SSH (`ssh-keyscan -p 10022 <host> \| ssh-keygen -lf -`).       |

### 6. Armazenamento, Spotify e WebRTC (Opcionais)

| Variável                 | Padrão   | Descrição                                                                             |
| ------------------------ | -------- | ------------------------------------------------------------------------------------- |
| `DATA_DIR` / `DATA_PATH` | `./data` | Diretório persistente (SQLite, sons, vídeos, thumbnails, avatar e identidade do bot). |
| `SPOTIFY_CLIENT_ID`      | —        | Client ID do [Spotify Developer Dashboard](https://developer.spotify.com/dashboard).  |
| `SPOTIFY_CLIENT_SECRET`  | —        | Client Secret do app no Spotify Developer Dashboard.                                  |
| `WEBRTC_STUN_URL`        | —        | URL STUN opcional (ex.: `stun:stun.l.google.com:19302`) para redes com NAT restrito.  |
| `WEBRTC_TURN_URL`        | —        | URL TURN opcional (ex.: `turn:turn.seudominio.com:3478`).                             |
| `WEBRTC_TURN_USERNAME`   | —        | Usuário do servidor TURN.                                                             |
| `WEBRTC_TURN_PASSWORD`   | —        | Senha do servidor TURN.                                                               |

---

## Como rodar localmente (Desenvolvimento)

### Pré-requisitos

- **Rust** (`1.100+`, configurável automaticamente via `mise install` usando `mise.toml`)
- **Node.js 24+** e **npm** (para o painel web `apps/web`)
- **FFmpeg** e **FFprobe** no `PATH` (`brew install ffmpeg` no macOS ou `sudo apt install -y ffmpeg` no Debian/Ubuntu)
- **yt-dlp** no `PATH` (`brew install yt-dlp` ou `python3 -m pip install yt-dlp`)

Confirme as ferramentas instaladas:

```bash
rustc --version
cargo --version
node -v
ffmpeg -version
ffprobe -version
yt-dlp --version
```

### Passo a passo local

1. Clone o repositório e instale as dependências do frontend:

   ```bash
   git clone <url-do-repositorio>
   cd <pasta-do-repositorio>
   npm ci
   ```

2. Crie e configure o `.env` na raiz do projeto:

   ```bash
   cp .env.example .env
   ```

   Defina `NODE_ENV=development` e preencha `TS_HOST` com o endereço do seu servidor TeamSpeak 6.

3. Inicie o backend Rust em um terminal:

   ```bash
   cd apps/server-rust
   cargo run
   ```

   _(Ou na raiz do repositório: `npm run dev:server`.)_

4. Inicie o frontend em outro terminal:

   ```bash
   npm run dev:web
   ```

5. Acesse o painel em `http://localhost:5173`. A documentação Swagger/OpenAPI fica em `http://localhost:3030/docs`.

> **Modo frontend com mocks (sem backend):** crie `apps/web/.env` com `DEBUG=true` para desenvolver a interface usando os dados simulados em `apps/web/src/mocks/`.

### Scripts úteis

#### Frontend e pacotes compartilhados (raiz do repositório)

```bash
npm run lint          # Verifica regras de ESLint
npm run format:check  # Verifica formatação com Prettier
npm run typecheck     # Valida tipagem TypeScript (web e shared)
npm test              # Executa testes do frontend
npm run build         # Compila o frontend para produção
```

#### Backend Rust (`apps/server-rust`)

```bash
cd apps/server-rust
cargo fmt --all -- --check
cargo clippy --all-targets --all-features -- -D warnings
cargo test --all-targets --all-features
cargo build --release
```

---

## Como rodar com Docker Compose (Produção / Servidor)

O `docker-compose.yml` constrói e sobe dois containers:

- `teamspeak-soundbot-server`: binário Rust compilado em modo `--release` com `ffmpeg`, `ffprobe` e `yt-dlp` embutidos (porta interna `3030`).
- `teamspeak-soundbot-web`: painel React servido via Nginx com proxy de `/api` e `/ws` para o backend, publicado em `${WEB_BIND_ADDRESS}:${WEB_PORT}`.

### Passo a passo com Docker

1. Crie e preencha o `.env` na raiz (`NODE_ENV=production`, `ADMIN_PASSWORD`, `JWT_SECRET`, `TS_HOST`, `WEB_BIND_ADDRESS`, `WEB_PORT`).
2. Garanta que a rede externa `teamspeak6_default` exista:

   ```bash
   docker network ls | grep teamspeak6_default || docker network create teamspeak6_default
   ```

3. Crie o diretório persistente de dados do backend Rust:

   ```bash
   mkdir -p apps/server-rust/data
   ```

4. Construa e suba os containers:

   ```bash
   docker compose up -d --build
   ```

5. Acompanhe os logs e acesse o painel em `http://<WEB_BIND_ADDRESS>:<WEB_PORT>`:

   ```bash
   docker compose ps
   docker compose logs -f teamspeak-soundbot-server
   ```

### Atualização e Backup

Todos os dados persistentes (SQLite, sons, vídeos, thumbnails, avatar e identidade do bot) ficam em `apps/server-rust/data/`:

```bash
# Atualizar mantendo os dados
git pull
docker compose build --no-cache --pull && docker compose up -d --force-recreate

# Backup completo
docker compose stop teamspeak-soundbot-server
cp -a apps/server-rust/data "./backup-soundbot-data-$(date +%Y%m%d-%H%M%S)"
docker compose start teamspeak-soundbot-server
```

---

## Solução de problemas comuns

- **Erro `Defina ADMIN_PASSWORD e JWT_SECRET em produção`:** preencha ambos os campos no `.env` e recrie os containers.
- **Erro `network teamspeak6_default declared as external, but could not be found`:** rode `docker network create teamspeak6_default` ou ajuste o nome da rede no `docker-compose.yml`.
- **Erro de bind mount em `./apps/server-rust/data`:** execute o `docker compose` na raiz do repositório após criar a pasta com `mkdir -p apps/server-rust/data`.
- **Painel não abre pela rede local:** altere `WEB_BIND_ADDRESS` no `.env` para `0.0.0.0` (ou o IP da LAN) e libere `WEB_PORT` no firewall.
- **Bot não entra no canal ou não aparece o avatar:** confira `TS_HOST`, `TS_PORT`, `TS_PASSWORD` e as permissões da identidade do bot no TeamSpeak 6.

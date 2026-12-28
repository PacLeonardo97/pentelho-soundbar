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

Para testar a biblioteca de sons, abra **Soundboard → Enviar som**, selecione dois arquivos e ajuste o nome e o volume de cada um. Selecione o trecho arrastando os marcadores sobre a forma de onda ou digitando os limites em milissegundos. Use **Reproduzir trecho** para ouvir a seleção e **Restaurar intervalo** para voltar ao arquivo completo. Cada arquivo tem um recorte independente. Na tabela, altere o volume de um som, recarregue a página e confira o valor. A transmissão usa o volume individual combinado com o volume global do Soundboard. O volume da música é independente.

O endpoint `POST /api/sounds` aceita multipart com `file` e, opcionalmente, `name` e `volume` (inteiro de 0 a 100), em qualquer ordem. Sem esses campos, o backend usa o nome do arquivo sem a extensão e volume 50. Para recortar, envie juntos `trim_start_ms` e `trim_end_ms`, com `0 ≤ início < fim ≤ duração original`. O backend grava o trecho em M4A/AAC e mede os metadados do resultado. Sem limites de recorte, o arquivo mantém o formato original.

Para investigar arquivos órfãos, execute `python3 scripts/list-orphan-sounds.py CAMINHO_DO_SQLITE DIRETORIO_DOS_SONS` sobre uma cópia consistente do armazenamento. O comando apenas lista candidatos. Arquivos `.sound-delete-<id>` podem indicar uma exclusão interrompida. Se o registro ainda existir, repetir a exclusão conclui a operação. Se o registro já tiver sido removido, revise o arquivo antes de qualquer intervenção.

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

As versões de referência são Node **24.20.0**, npm **11.19.0**, Rust/Cargo
**1.100.1** e cargo-watch **8.5.3**. Mise é recomendado e opcional.
Consulte [Toolchains](docs/TOOLCHAINS.md) para a auditoria, pacotes do sistema,
instalação manual, manutenção de versões e diagnóstico.

Com Mise instalado (mínimo e referência testada **2026.11.15**):

```bash
mise install
make setup
make doctor
make dev
```

Sem Mise, instale as versões acima, componentes Rust `rustfmt`/`clippy`, Python

> = 3.11 e os pacotes de mídia/build descritos na documentação:

```bash
make check-env
make setup
make dev
```

Prepare os `.env` pelos exemplos existentes antes de conectar o backend ao TeamSpeak.
`make` inicia frontend e backend simultaneamente pelo Turbo com TUI e hot reload.
Use `make dev-backend` ou `make dev-frontend` para iniciar apenas um serviço.
`npm run dev:web` e `npm run dev:server` também funcionam diretamente.
`npm run dev` continua iniciando apenas o frontend.
O painel local fica em `http://localhost:5173` e a API em `http://localhost:3030/docs`.
`make doctor`, `make versions` e `make help` exibem diagnósticos e comandos disponíveis.
Nenhuma ferramenta é instalada automaticamente durante `make dev`.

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

### Publicação multiarch e retenção no GHCR

O workflow `Deploy Raspberry Pi` constrói backend e frontend em runners nativos
AMD64 e ARM64. Ambos recebem o mesmo SHA completo; `latest` só é promovida depois
da validação dos dois índices multiarch. O marcador `production` só avança após
`docker compose --wait` confirmar o deploy saudável no Raspberry Pi.

Depois desse sucesso, a retenção mantém `latest` e os dois SHAs completos anteriores
comuns aos serviços. Tags de releases e outras tags explícitas são preservadas,
assim como os manifests de arquitetura e atestações alcançáveis pelas versões
mantidas. Manifests sem tags só são candidatos após 24 horas, sem referências de
manifests preservados. Divergências entre os serviços, inventário incompleto,
retagging concorrente ou erros de API bloqueiam a limpeza.

Para revisar sem publicar nem fazer deploy, execute o workflow separado
`Maintenance - GHCR Retention` (`maintenance-ghcr.yml`) com `dry_run=true`. O artefato JSON
mostra os candidatos; o padrão do script também é dry-run. Para aplicação manual, o commit selecionado
no disparo precisa coincidir com `latest` e `production`; desmarque dry-run somente
após revisar o plano. Publicação, deploy e limpeza compartilham a mesma exclusão de
concorrência. O token do workflow precisa de acesso administrativo aos dois pacotes
GHCR; a associação ao repositório é indicada pelo label OCI `source`.
Veja as [permissões para exclusão de pacotes](https://docs.github.com/en/packages/learn-github-packages/deleting-and-restoring-a-package).

Cada build publica artefatos com testes de runtime offline e medidas por arquitetura.
Para medir uma imagem local com o mesmo procedimento:

```bash
docker image save --platform linux/arm64 --output /tmp/soundbot-image.tar IMAGE:TAG
python3 -B scripts/image-size-report.py /tmp/soundbot-image.tar \
  --architecture arm64 --output /tmp/soundbot-image-size.json
```

O relatório verifica os digests e separa bytes comprimidos das camadas e bytes dos
TARs descomprimidos. Para arquivos `docker save` legados, informe também
`--reference IMAGE@DIGEST`: os tamanhos comprimidos são lidos do manifest real do
registry e os arquivos locais são conferidos contra seus digests, sem estimativas.
A soma exibida pelo Docker Desktop também pode incluir o cache
local de conteúdo e snapshots; ela não equivale ao download de uma arquitetura.
A publicação usa gzip nível 9, compatível com clientes Docker existentes. Os codecs, filtros e aceleração do FFmpeg são mantidos. Toolchains e SDKs ficam nos
stages de build; Python permanece no backend para yt-dlp.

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

### Adaptação do vídeo por feedback RTCP

O encoder compartilhado usa a política de adaptação da Streamforge. PLI/FIR
solicitam um novo segmento iniciado por keyframe; RR reduz bitrate por perda
reportada e REMB limita o bitrate pela estimativa do receptor mais restritivo.
O intervalo mínimo entre substituições é de 5 segundos, com limites de 128 a
2000 kbit/s, redução de 20% e aumento de 10% após três relatórios saudáveis de
todos os viewers ativos. Observações expiram após 15 segundos. NACK permanece
na retransmissão limitada da biblioteca e não é tratado como medição de banda.

As substituições encerram o encoder anterior antes de iniciar outro, mantendo
as conexões WebRTC e a continuidade de SSRC, sequência, timestamps e PictureID.
O ponto de retomada pode repetir a última unidade aceita pelo publisher. Pausa,
seek, cancelamento e mudanças de viewers descartam feedback que ficou na fila.
A fila RTCP é limitada; lag invalida observações em vez de disparar reinícios.

Vídeo usa clock RTP de 90 kHz; Opus usa 48 kHz. A posição exibida é relativa ao
segmento aceito pelo publisher, não à reprodução remota. Sender Reports brutos
do FFmpeg não são encaminhados após reescrita RTP; os reports WebRTC pertencem
ao publisher. Jitter RR permanece em ticks do clock da track; RTT, banda efetiva,
drift remoto e renderização no TeamSpeak exigem validação própria. Substituições
podem introduzir uma pausa de recodificação, inclusive em fontes YouTube/torrent.

### Resiliência e recuperação do CD

O push na main executa somente o CD. O CI e seu Quality Gate continuam separados,
com evidência do Git tree validado e vínculo ao PR integrado. Se o artefato de CI
expirar, execute manualmente `CI - Quality Checks` na **mesma main/commit** e aguarde
o Quality Gate e a evidência. Depois execute `CD - Production` na main usando
`validation_run_id` com o ID dessa nova execução. Um commit direto sem PR integrado,
outro tree, workflow, branch, repositório ou artefato inválido continua bloqueado.

O deploy exige `PI_SSH_KNOWN_HOSTS` no ambiente de produção com a chave pública do
host verificada por canal confiável; não usa descoberta automática/aceitação de
host keys. Os demais secrets SSH/ZeroTier/GHCR existentes são preservados. O host
precisa de Python 3, Docker e Compose com suporte a `--wait`; nada é instalado
implicitamente. Credenciais temporárias são removidas ao terminar. Não são criados
arquivos de logs locais.

Antes de alterar containers, o CD captura os digests e revisões **realmente em
execução**, confirma os health checks e protege o par com a tag `rollback` no GHCR.
As tags `recovery-latest` e `recovery-production` preservam as âncoras antes da
promoção; uma reexecução repara uma promoção parcial verificável antes de tentar
novamente. O GHCR não oferece transação atômica entre pacotes: tags podem divergir
transitoriamente durante a promoção; consumidores do CD usam somente o par de
digests verificado, nunca um par `latest` observado parcialmente. Retenção e deploy
compartilham a exclusão existente e preservam essas referências e seus manifests.

O host mantém `.cd-deployment-state.json` (estado restrito, não log) e um lock no
diretório Compose. Pull ocorre antes de qualquer substituição. Falha de deploy ou
health check restaura **ambos** os digests anteriores e valida os dois serviços.
Rollback falho ou conexão perdida sem confirmação permanece sinalizado como falha
ou estado não verificado; o journal permite recuperar uma tentativa interrompida.
Não há `down -v`, prune, remoção de órfãos ou recriação de serviços fora do par.

O CD compara os blobs de migração, schema, SQL e inicialização do banco entre as
revisões antiga/nova. Mudanças bloqueiam o deploy automático e exigem manutenção
controlada com análise de compatibilidade. O rollback automático não restaura
cópias antigas do SQLite nem descarta escritas feitas durante a tentativa; volumes
e dados permanecem no lugar. Mudanças semânticas de dados continuam exigindo revisão
no PR, mesmo quando não alteram o schema.

O Step Summary consolida autorização, builds/publicação, ZeroTier/SSH, imagens,
tempos, health checks e rollback, inclusive em falhas. Uma notificação GitHub é
publicada no PR integrado, com revisão, duração, rollback e link da execução. O
marcador por execução/tentativa permite atualizar a mesma notificação sem duplicá-la;
falha de notificação não altera o resultado original do deploy. Entrega por email
segue as preferências de notificações dos participantes no GitHub.

Na recuperação, o CD tenta primeiro as imagens locais. Se alguma não estiver em
cache, baixa somente a referência GHCR `@sha256` registrada no journal e verifica
a revisão antes do Compose. Isso também vale para deploy interrompido; o snapshot
de recuperação recebe credenciais temporárias, sem exigir login de rede quando
as imagens já estão em cache. Falha no download mantém o estado pendente e não
é apresentada como rollback confirmado.

O relatório diferencia `deploy_not_started`, `previous_preserved`, rollback
executado/validado e `deployment_state_unverified`. Depois de perder SSH, encontrar
a versão antiga saudável prova apenas que ela está preservada. Confirmação de
rollback exige recuperação observada ou recibo do mesmo identificador de transação;
um recibo de uma tentativa anterior não serve como confirmação.

O primeiro deploy reconhece o formato anterior de containers com tags de SHA
completo, mesmo sem label OCI de revisão no container. A associação é verificada
contra o índice GHCR imutável antes de qualquer mudança. Imagens sem digest ou sem
proveniência verificável continuam bloqueadas; não há inferência por `latest`.
A detecção de compatibilidade também inspeciona o conteúdo de fontes e scripts
para operações SQL/SQLite fora dos nomes convencionais, além de startup, manifests
e SQL externo. É uma proteção conservadora, não uma prova de compatibilidade
semântica; mudanças ambíguas ou ilegíveis exigem manutenção controlada.

Para containers legados sem label e com referência `latest`, o bootstrap usa o
RepoDigest da imagem realmente executada e resolve a revisão pelo índice GHCR
**desse digest**, nunca pela posição atual da tag. O par só é autorizado após
verificação de uma revisão comum. A fase de aplicação verifica novamente que os
digests em execução ainda são os capturados antes de usar essa identidade.

---

## Discord Activity (Vídeo no Discord com Isolamento Público/Privado)

A reprodução de vídeo destinada ao **Discord** (`MediaTarget::Discord`) reutiliza a
mesma factory (`VideoDistributor` / `VideoOutputAdapter`), fila por destino, volume
persistido, histórico, prefetch e pipeline `StreamForge` já usados por Web e
TeamSpeak, entregando o stream VP8 + Opus (`video/webm; codecs="vp8, opus"`) em
tempo real sem transcodificação duplicada e sem acionar o Songbird.

### Arquitetura pública vs. privada

O container `teamspeak-soundbot-web` (NGINX) expõe dois pontos de entrada
independentes, sem criar outro container NGINX e sem publicar a porta interna do
backend (`3030`):

| Entrada          | Porta interna                         | Publicação padrão no Compose                          | Escopo                                                                                                   |
| ---------------- | ------------------------------------- | ----------------------------------------------------- | -------------------------------------------------------------------------------------------------------- |
| Painel privado   | `80` (`apps/web/nginx.conf`)          | `${WEB_BIND_ADDRESS:-127.0.0.1}:${WEB_PORT:-8080}:80` | Painel administrativo, `/api/*` e `/ws` (restrito à LAN / VPN privada)                                   |
| Discord Activity | `81` (`apps/web/nginx-activity.conf`) | `127.0.0.1:${ACTIVITY_PORT:-8081}:81`                 | Exclusivamente bundle isolado da Activity e `/api/activity/*` (apenas loopback local para túnel reverso) |

### Rotas públicas permitidas na porta `81` (bloqueio por padrão)

Todas as demais rotas (`/api/*`, `/ws`, `/docs`, `/api/host-admin/*`, `/api/settings`,
`/api/auth/*`, `/api/videos/*`, barras duplicadas, caminhos codificados e arquivos
internos) retornam `404`, inclusive com cookie administrativo válido (`Cookie` é
removido pelo NGINX em todos os repasses da porta `81`):

- `GET /` e `GET /activity` — documento HTML isolado da Discord Activity (`/usr/share/nginx/activity`, sem bundles administrativos `main-*.js` ou `forms-*.js`).
- `GET /assets/*` — apenas os assets estritamente referenciados por `activity.html`.
- `GET /api/activity/config` — retorna `{ enabled, clientId }` (nunca expõe segredos).
- `POST /api/activity/token` — troca server-side do código OAuth2 do Discord + validação de presença no canal de voz + emissão de token Bearer HMAC-SHA256 revogável.
- `POST /api/activity/refresh` — renovação com rotação de `jti` para transmissões superiores a 15 minutos.
- `POST /api/activity/revoke` — revogação explícita da sessão do espectador.
- `GET /api/activity/session` — estado sanitizado da transmissão Discord ativa (`Authorization: Bearer`).
- `GET /api/activity/stream` — stream progressivo `video/webm; codecs="vp8, opus"` consumido via MSE com `Authorization: Bearer` (nunca via query string).

### Variáveis de ambiente (opcionais — desabilitada por padrão)

```dotenv
ACTIVITY_PORT=8081
DISCORD_ACTIVITY_ENABLED=false
DISCORD_ACTIVITY_CLIENT_ID=
DISCORD_ACTIVITY_CLIENT_SECRET=
```

### Configuração do Discord Developer Portal e Cloudflare Tunnel

1. **Discord Developer Portal:** na aplicação existente do bot, ative **Activities** e configure o **URL Mapping** raiz (`/`) para o domínio HTTPS público da Activity (ex.: `https://activity.seu-dominio.exemplo`).
2. **Cloudflare Tunnel:** encaminhe o hostname público (ex.: `activity.seu-dominio.exemplo`) exclusivamente para `http://127.0.0.1:8081` no host. Nunca aponte o túnel público para a porta privada (`8080`) nem para o backend (`3030`).
3. **Abertura no Discord:** em um canal de voz do servidor, execute `<prefix> watch` (ou `assistir` / `activity`) para o bot gerar o convite oficial da Embedded Application.

### Validação após deploy

1. Confirme que o painel privado continua acessível em `http://<WEB_BIND_ADDRESS>:<WEB_PORT>/`.
2. No host, valide o isolamento da entrada pública em loopback:
   - `curl -fsS http://127.0.0.1:8081/` retorna o HTML da Activity.
   - `curl -s -o /dev/null -w "%{http_code}\n" http://127.0.0.1:8081/api/settings` retorna `404`.
   - `curl -s -o /dev/null -w "%{http_code}\n" http://127.0.0.1:8081/api/host-admin/overview` retorna `404`.
   - `curl -s -o /dev/null -w "%{http_code}\n" http://127.0.0.1:8081/ws` retorna `404`.
3. Com `DISCORD_ACTIVITY_ENABLED=true`, abra a Activity no Discord com dois participantes no mesmo canal de voz, inicie um vídeo no destino **Discord** e confirme sincronização, entrada tardia, volume local independente e reconexão.

### Desativação e rollback

- **Desativação imediata:** defina `DISCORD_ACTIVITY_ENABLED=false` no `.env` e reinicie o backend. Todas as rotas `/api/activity/*` passam a responder `503` sem afetar TeamSpeak, Web ou Discord Voice.
- **Rollback de deploy:** o `deploy-production.py` detecta `81/tcp` nos metadados da imagem web; ao realizar rollback para uma revisão anterior sem a porta `81`, o override `.cd-images.json` remove automaticamente o mapeamento adicional preservando o acesso privado na porta `80`.

### Requisitos de segurança e limitações conhecidas

- **Presença real no canal de voz (fail-closed):** o backend valida `guildId`, `channelId` e `userId` contra o estado ao vivo do Gateway Discord (e revoga automaticamente sessões quando o participante sai do canal). Se o Gateway estiver desconectado, as requisições autenticadas falham fechadas (`503`).
- **Limitação oficial da API Discord (`instance_id`):** a API pública de bots do Discord não expõe listagem de `instance_id` ativos por canal; o backend vincula a transmissão Discord ativa ao primeiro escopo `(guildId, channelId, instanceId)` autorizado no canal de voz e bloqueia acessos cruzados de outros servidores, canais ou instâncias (`403`).
- **Auditoria do SDK cliente:** `@discord/embedded-app-sdk@2.5.0` depende transitivamente de `zod <4.6.6` (vulnerabilidade alta `GHSA-mrhx-c7xc-m3w5` sem correção upstream). Para manter zero vulnerabilidades em produção, o cliente utiliza ponte RPC tipada com validação estrita de `event.source === window.parent`, allowlist HTTPS de origens Discord (`*.discord.com` / `*.discordsays.com`), fixação de `targetOrigin` após handshake e zero tokens em URLs.

# SoundBot — Bot de Áudio, Música e Vídeo para TeamSpeak 6

**SoundBot** é um bot open-source de mídia com painel web em tempo real para servidores **TeamSpeak 6**. Ele se conecta ao seu servidor como um cliente de voz e vídeo real, permitindo tocar efeitos sonoros, músicas e transmissões de vídeo (incluindo biblioteca local, YouTube e Torrent sob demanda) diretamente nos canais de voz — tudo controlado pelo navegador ou por comandos no chat do TeamSpeak.

## O que o projeto faz

- **Soundboard e comandos personalizados:** envie arquivos `.mp3`, `.ogg`, `.wav`, `.flac` ou `.m4a`, ajuste o volume individual de cada áudio e associe comandos de chat (ex.: `!pentelho risada`) com cooldown configurável.
- **Music Player:** pesquise e reproduza faixas e playlists do YouTube e YouTube Music, consulte metadados do Spotify, gerencie favoritos, playlists, volume independente, pausa e avanço (`seek`).
- **Transmissão de vídeo (Screen Sharing via WebRTC):** transmita vídeos para o canal de voz a partir de arquivos locais enviados pelo painel, links/pesquisas do YouTube ou **Magnet Links (Torrent)** sob demanda com buffer limitado em memória.
- **Fila unificada com prefetch automático:** sons, músicas e vídeos compartilham a mesma fila de reprodução (com reordenação, shuffle e repetição). Enquanto qualquer mídia está tocando, o próximo item da fila já é pré-carregado em segundo plano — inclusive entre tipos diferentes (música → vídeo/torrent e vice-versa).
- **Gerenciamento automático de canais (Auto-Channel):** monitora os canais via ServerQuery, move o bot automaticamente para canais ocupados, desconecta quando o servidor fica vazio e reconecta quando alguém entra.
- **Painel web em tempo real:** dashboard de controle, histórico unificado de reproduções, logs de status via WebSocket, documentação interativa da API em `/docs` e página de **Configurações** para alterar preferências do bot sem precisar reiniciar o servidor.

### Stack principal

- **Backend (`apps/server`):** Node.js 24, TypeScript, Fastify, SQLite (`better-sqlite3`), FFmpeg/FFprobe, Opus, WebRTC (`werift`), `yt-dlp`, WebSocket.
- **Frontend (`apps/web`):** React, TypeScript, Vite, Tailwind CSS, TanStack Query, TanStack Form, Zod, Zustand.
- **Pacotes compartilhados (`packages/`):** `@soundbot/shared` (contratos) e `@soundbot/code-style` (ESLint, Prettier e TypeScript).

---

## Configuração do `.env`

O projeto separa claramente **infraestrutura/credenciais** (arquivo `.env`) de **preferências administrativas** (persistidas no SQLite e editáveis pela página **Configurações** do painel, como nome do bot, canal padrão, prefixo de comandos, volumes, limites de upload e habilitação de módulos de música, vídeo, torrent e TTS).

Crie o arquivo `.env` na raiz do repositório a partir do exemplo:

```bash
cp .env.example .env
```

Abaixo estão todas as variáveis suportadas e **onde encontrar ou gerar cada valor**.

### 1. Execução

| Variável    | Obrigatória | Padrão              | Descrição e onde configurar                                                                                    |
| ----------- | ----------- | ------------------- | -------------------------------------------------------------------------------------------------------------- |
| `NODE_ENV`  | Não         | `development`       | Use `production` no Docker/servidor e `development` localmente. Em `production`, senha e JWT são obrigatórios. |
| `TZ`        | Não         | `America/Sao_Paulo` | Fuso horário no formato IANA (ex.: `America/Sao_Paulo`, `UTC`). Usado em logs e timestamps.                    |
| `LOG_LEVEL` | Não         | `info`              | Nível de logs do backend (`fatal`, `error`, `warn`, `info`, `debug`, `trace`, `silent`).                       |

### 2. Painel Web e Rede

| Variável           | Obrigatória | Padrão      | Descrição e onde buscar                                                                                                                             |
| ------------------ | ----------- | ----------- | --------------------------------------------------------------------------------------------------------------------------------------------------- |
| `WEB_PORT`         | Não         | `8080`      | Porta HTTP onde o painel web será publicado pelo Docker Compose.                                                                                    |
| `WEB_BIND_ADDRESS` | Não         | `127.0.0.1` | IP da interface do host onde a porta será exposta. Use `127.0.0.1` (somente local), `0.0.0.0` (toda a rede) ou o IP da sua LAN/VPN (ex.: ZeroTier). |

> **Atenção:** o `.env.example` traz um IP de exemplo em `WEB_BIND_ADDRESS`. Altere para `127.0.0.1`, `0.0.0.0` ou para o IP real da máquina onde o Docker está rodando antes de subir os containers.

### 3. Autenticação e Segurança

| Variável         | Obrigatória        | Padrão  | Descrição e onde gerar                                                                                                              |
| ---------------- | ------------------ | ------- | ----------------------------------------------------------------------------------------------------------------------------------- |
| `ADMIN_USERNAME` | Não                | `admin` | Nome de usuário administrador para acessar o painel web.                                                                            |
| `ADMIN_PASSWORD` | **Sim (produção)** | —       | Senha forte definida por você para login no painel. É sincronizada no banco a cada inicialização do backend.                        |
| `JWT_SECRET`     | **Sim (produção)** | —       | Chave secreta longa e aleatória para assinar os cookies de sessão. Gere uma com `openssl rand -hex 32`.                             |
| `COOKIE_SECURE`  | Não                | `false` | Deixe `false` ao acessar o painel por HTTP na rede local. Defina `true` apenas se o painel estiver atrás de um proxy reverso HTTPS. |

Exemplo para gerar um `JWT_SECRET` seguro no terminal:

```bash
openssl rand -hex 32
```

### 4. Conexão de Voz — TeamSpeak 6

O bot conecta-se como um cliente de voz no servidor TeamSpeak 6 que você já administra.

| Variável              | Obrigatória | Padrão | Descrição e onde buscar                                                                                                                                                                                  |
| --------------------- | ----------- | ------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `TS_HOST`             | **Sim**     | —      | IP, domínio ou nome do container do servidor TeamSpeak 6, **sem** `ts3server://`, `http://` ou `:porta`. Se o TS6 estiver no mesmo Docker Compose/rede, use o nome do serviço (ex.: `teamspeak-server`). |
| `TS_PORT`             | Não         | `9987` | Porta UDP de voz do servidor TS6 (a mesma usada no cliente TeamSpeak; padrão `9987`).                                                                                                                    |
| `TS_PASSWORD`         | Se houver   | —      | Senha de entrada do servidor TeamSpeak. Deixe vazio se o servidor não exigir senha.                                                                                                                      |
| `TS_CHANNEL_PASSWORD` | Se houver   | —      | Senha do canal inicial configurado no painel (`channel`). Deixe vazio se o canal não tiver senha.                                                                                                        |

> **Permissões no TeamSpeak 6:** certifique-se de que o grupo/identidade do bot possui permissão para entrar nos canais, falar e listar usuários (`i_channel_join_power`, `i_client_talk_power` e `i_channel_subscribe_power`). A identidade do bot é salva em `apps/server/data/identity/` — faça backup dessa pasta para não perder as permissões atribuídas ao bot.

### 5. ServerQuery (Opcional — para Auto-Channel)

Necessário apenas se você quiser usar o **gerenciamento automático de canais** (detectar usuários online mesmo quando o bot está desconectado do canal de voz).

| Variável                    | Obrigatória | Padrão             | Descrição e onde buscar                                                                                                                                        |
| --------------------------- | ----------- | ------------------ | -------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `TS_QUERY_HOST`             | Não         | Valor de `TS_HOST` | Host do ServerQuery. Deixe vazio para reutilizar `TS_HOST`.                                                                                                    |
| `TS_QUERY_PROTOCOL`         | Não         | `ssh`              | Protocolo do ServerQuery: `ssh` (recomendado) ou `raw` (TCP texto puro).                                                                                       |
| `TS_QUERY_PORT`             | Não         | `10022` / `10011`  | Porta do ServerQuery (`10022` padrão para `ssh`; `10011` padrão para `raw`). Confira no `docker-compose` ou configuração do seu servidor TS6.                  |
| `TS_QUERY_SERVER_ID`        | Não         | `1`                | ID do virtual server no TeamSpeak (normalmente `1` em instalações com um único servidor).                                                                      |
| `TS_QUERY_USER`             | Se usar     | —                  | Usuário ServerQuery (ex.: `serveradmin` ou um login Query criado no cliente TeamSpeak em **Tools → ServerQuery Login**).                                       |
| `TS_QUERY_PASSWORD`         | Se usar     | —                  | Senha do usuário ServerQuery — exibida nos logs da primeira inicialização do servidor TeamSpeak ou gerada ao criar o ServerQuery Login.                        |
| `TS_QUERY_HOST_FINGERPRINT` | Opcional    | —                  | Fingerprint SHA-256 da chave SSH do ServerQuery (para fixar a verificação do host SSH). Pode ser obtido via `ssh-keyscan -p 10022 <host> \| ssh-keygen -lf -`. |

### 6. Armazenamento

| Variável    | Obrigatória | Padrão   | Descrição                                                                                                                                                           |
| ----------- | ----------- | -------- | ------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `DATA_PATH` | Não         | `./data` | Diretório onde ficam SQLite, sons, vídeos, thumbnails e identidade do bot. Localmente é relativo a `apps/server`. No Docker o Compose fixa `/app/apps/server/data`. |

### 7. Spotify (Opcional — pesquisa e metadados)

A integração com Spotify permite pesquisar faixas e importar metadados de playlists/álbuns (a API do Spotify não fornece stream de áudio direto).

| Variável                | Obrigatória | Padrão | Descrição e onde buscar                                                                                                                        |
| ----------------------- | ----------- | ------ | ---------------------------------------------------------------------------------------------------------------------------------------------- |
| `SPOTIFY_CLIENT_ID`     | Opcional    | —      | Acesse o [Spotify Developer Dashboard](https://developer.spotify.com/dashboard), crie um App e copie o **Client ID** nas configurações do app. |
| `SPOTIFY_CLIENT_SECRET` | Opcional    | —      | Na mesma página do app no Spotify Developer Dashboard, clique em **View client secret** e copie o **Client Secret**.                           |

Após configurar no `.env` e reiniciar o backend, ative a opção **Spotify** na tela **Configurações** do painel web.

### 8. WebRTC — STUN/TURN (Opcional — para transmissão de vídeo em redes com NAT restrito)

Na maioria das redes locais ou VPNs diretas, deixe vazio. Preencha se espectadores não conseguirem estabelecer conexão WebRTC com o stream de vídeo.

| Variável               | Obrigatória | Padrão | Descrição e onde buscar                                                                                                                |
| ---------------------- | ----------- | ------ | -------------------------------------------------------------------------------------------------------------------------------------- |
| `WEBRTC_STUN_URL`      | Opcional    | —      | URL de um servidor STUN (ex.: `stun:stun.l.google.com:19302` ou seu servidor próprio).                                                 |
| `WEBRTC_TURN_URL`      | Opcional    | —      | URL de um servidor TURN (ex.: `turn:turn.seudominio.com:3478` ou `turns:...`), obtida no seu serviço TURN (como `coturn` ou provedor). |
| `WEBRTC_TURN_USERNAME` | Opcional    | —      | Usuário de autenticação do servidor TURN.                                                                                              |
| `WEBRTC_TURN_PASSWORD` | Opcional    | —      | Senha/credencial do servidor TURN.                                                                                                     |

---

## Como rodar localmente (Desenvolvimento)

### Pré-requisitos

- **Node.js 24+** e **npm**
- **FFmpeg** e **FFprobe** disponíveis no `PATH`
  - macOS (Homebrew): `brew install ffmpeg`
  - Debian / Ubuntu: `sudo apt update && sudo apt install -y ffmpeg`
- **yt-dlp** disponível no `PATH` (necessário para músicas e vídeos do YouTube)
  - `python3 -m pip install yt-dlp` (ou `brew install yt-dlp`)

Confirme as ferramentas instaladas:

```bash
node -v
ffmpeg -version
ffprobe -version
yt-dlp --version
```

### Passo a passo local

1. Clone o repositório e instale as dependências:

   ```bash
   git clone <url-do-repositorio>
   cd <pasta-do-repositorio>
   npm ci
   ```

2. Crie e configure o `.env` na raiz do projeto:

   ```bash
   cp .env.example .env
   ```

   Para rodar localmente, defina `NODE_ENV=development` (ou preencha `ADMIN_PASSWORD` e `JWT_SECRET` mesmo em desenvolvimento) e configure `TS_HOST` com o endereço do seu servidor TeamSpeak 6.

3. Inicie o backend em um terminal:

   ```bash
   npm run dev:server
   ```

4. Inicie o frontend em outro terminal:

   ```bash
   npm run dev:web
   ```

5. Acesse o painel em `http://localhost:5173`. A documentação Swagger da API fica disponível em `http://localhost:3030/docs`.

> **Modo frontend com mocks (sem backend):** se você quiser desenvolver apenas a interface sem subir o servidor, crie `apps/web/.env` com `DEBUG=true`. Quando o backend não responder, o frontend usará automaticamente os dados simulados em `apps/web/src/mocks/`.

### Scripts úteis

```bash
npm run check       # Executa lint, verificação de formatação, typecheck e testes do backend
npm run lint        # Verifica regras de ESLint em todos os workspaces
npm run format      # Formata o projeto com Prettier
npm run typecheck   # Valida tipagem TypeScript (server, web e shared)
npm test            # Executa a suíte de testes do backend
npm run build       # Compila backend e frontend para produção
```

---

## Como rodar com Docker Compose (Produção / Servidor)

O `docker-compose.yml` constrói e sobe dois containers:

- `teamspeak-soundbot-server`: backend Node.js 24 já com `ffmpeg`, `ffprobe` e `yt-dlp` embutidos (porta interna `3030`, não exposta externamente).
- `teamspeak-soundbot-web`: painel web servido via Nginx, fazendo proxy de `/api` e WebSocket para o backend e publicado em `${WEB_BIND_ADDRESS}:${WEB_PORT}`.

### O que fazer antes de executar o `docker compose`

1. **Garanta que Docker e Docker Compose v2 estejam instalados:**

   ```bash
   docker --version
   docker compose version
   ```

2. **Crie e preencha o `.env` na raiz do projeto:**

   ```bash
   cp .env.example .env
   ```

   Verifique obrigatoriamente estes campos antes de subir:
   - `NODE_ENV=production`
   - `ADMIN_USERNAME` e `ADMIN_PASSWORD` (obrigatório em produção)
   - `JWT_SECRET` (obrigatório em produção — gere com `openssl rand -hex 32`)
   - `TS_HOST` e `TS_PORT` (endereço do servidor TeamSpeak 6)
   - `WEB_BIND_ADDRESS` (ajuste para `127.0.0.1`, `0.0.0.0` ou o IP da interface de rede desejada) e `WEB_PORT` (padrão `8080`)
   - `COOKIE_SECURE=false` para HTTP local/LAN ou `true` se houver proxy reverso HTTPS

3. **Prepare a rede externa `teamspeak6_default`:**

   O `docker-compose.yml` conecta os serviços à rede externa `teamspeak6_default` para se comunicar diretamente com um servidor TeamSpeak 6 em Docker.
   - **Se o seu servidor TeamSpeak 6 já roda em Docker nessa rede:** verifique com `docker network ls` se `teamspeak6_default` já existe e use o nome do container/serviço do TS6 em `TS_HOST` (ex.: `TS_HOST=teamspeak-server`).
   - **Se o seu servidor TeamSpeak 6 roda em outra máquina ou fora do Docker:** crie a rede antes de subir o Compose (ou remova/ajuste a rede externa no `docker-compose.yml`):

     ```bash
     docker network create teamspeak6_default
     ```

     E informe o IP ou domínio alcançável do servidor TS6 em `TS_HOST`.

4. **Confirme a existência do diretório persistente `apps/server/data`:**

   O `docker-compose.yml` monta `./apps/server/data` em `/app/apps/server/data` com `create_host_path: false` (proteção para impedir que o Docker crie silenciosamente uma pasta vazia caso o comando seja rodado no diretório errado). Certifique-se de executar o comando na raiz do repositório e que a pasta existe:

   ```bash
   mkdir -p apps/server/data
   ```

5. **Construa e inicie os containers:**

   ```bash
   docker compose up -d --build
   ```

6. **Acompanhe a inicialização e os logs:**

   ```bash
   docker compose ps
   docker compose logs -f teamspeak-soundbot-server
   ```

7. **Acesse o painel web:**

   Abra `http://<WEB_BIND_ADDRESS>:<WEB_PORT>` no navegador (por exemplo, `http://127.0.0.1:8080`), faça login com `ADMIN_USERNAME` e `ADMIN_PASSWORD` e abra a página **Configurações** para definir o nome do bot, canal padrão, prefixo de comandos, volumes e habilitar recursos como **Módulo de vídeo**, **Torrent** ou **Auto-Channel**.

### Atualizando os containers sem perder dados

Todos os dados persistentes (banco SQLite, sons, vídeos, thumbnails e identidade do bot) ficam no host dentro de `apps/server/data/`. Para atualizar a versão do projeto mantendo seus dados:

```bash
git pull
docker compose build --no-cache --pull && docker compose up -d --force-recreate
```

### Backup

Para fazer backup completo da instalação, pare o container do backend (ou use `.backup` do SQLite) e copie toda a pasta `apps/server/data/`:

```bash
docker compose stop teamspeak-soundbot-server
cp -a apps/server/data "./backup-soundbot-data-$(date +%Y%m%d-%H%M%S)"
docker compose start teamspeak-soundbot-server
```

### Solução de problemas comuns

- **Erro `Defina ADMIN_PASSWORD e JWT_SECRET em produção`:** preencha ambos os campos no `.env` e recrie os containers com `docker compose up -d --force-recreate`.
- **Erro `network teamspeak6_default declared as external, but could not be found`:** execute `docker network create teamspeak6_default` ou ajuste o nome da rede no `docker-compose.yml` para a rede do seu TeamSpeak.
- **Erro de bind mount em `./apps/server/data`:** garanta que está executando `docker compose` na raiz do repositório e rode `mkdir -p apps/server/data`.
- **Painel não abre pela rede local:** verifique `WEB_BIND_ADDRESS` no `.env` (use `0.0.0.0` ou o IP da máquina na rede em vez de `127.0.0.1`) e libere a porta configurada em `WEB_PORT` no firewall.
- **Bot não entra no canal ou ninguém ouve o áudio:** revise `TS_HOST`, `TS_PORT`, `TS_PASSWORD` e confirme que a identidade do bot possui permissões de entrada, fala e inscrição de canais no TeamSpeak 6.

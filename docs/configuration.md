# Arquitetura de configuração

O backend separa quatro fontes. Nenhum serviço de domínio acessa `process.env` diretamente. `config/env.ts` valida a infraestrutura e omite valores dos erros; `config/legacy.ts` captura somente chaves não secretas necessárias à migração. Scripts de instalação continuam usando `NODE_ENV`/`CI` por serem ferramentas externas à aplicação.

| Fonte      | Responsabilidade                       | Implementação                                                                                           |
| ---------- | -------------------------------------- | ------------------------------------------------------------------------------------------------------- |
| Ambiente   | Infraestrutura, rede e credenciais     | `config/env.ts`                                                                                         |
| Constantes | Valores internos estáveis              | `config/constants/*.constants.ts`                                                                       |
| Defaults   | Limites e qualidade tipados            | `config/defaults/*.defaults.ts`, `config/operational.ts`                                                |
| Settings   | Preferências administrativas no SQLite | `modules/settings/repositories/settings-repository.ts`, `modules/settings/services/settings-service.ts` |

`config/environment.ts` e `config/video.ts` são facades de compatibilidade dos consumidores existentes. Elas derivam os valores das fontes acima; não criam outra persistência nem leem variáveis legadas. `config/index.ts` reúne os exports internos.

## Ambiente

`.env` local: **56 → 27 variáveis**. `.env.example`: **76 → 27**.

Variáveis mantidas/disponibilizadas:

```text
NODE_ENV TZ LOG_LEVEL
WEB_PORT WEB_BIND_ADDRESS
TS_HOST TS_PORT TS_PASSWORD TS_CHANNEL_PASSWORD
TS_QUERY_HOST TS_QUERY_PORT TS_QUERY_SERVER_ID TS_QUERY_USER
TS_QUERY_PASSWORD TS_QUERY_HOST_FINGERPRINT TS_QUERY_PROTOCOL
DATA_PATH
ADMIN_USERNAME ADMIN_PASSWORD JWT_SECRET COOKIE_SECURE
SPOTIFY_CLIENT_ID SPOTIFY_CLIENT_SECRET
WEBRTC_STUN_URL WEBRTC_TURN_URL WEBRTC_TURN_USERNAME WEBRTC_TURN_PASSWORD
```

`TS_QUERY_HOST` vazio utiliza `TS_HOST`. `TS_QUERY_PROTOCOL` conserva o padrão constante `ssh`, mas permanece um override de infraestrutura porque existem instalações e testes com ServerQuery TCP raw; não é preferência de negócio. Sem porta explícita, SSH usa 10022 e raw usa 10011. `COOKIE_SECURE` permanece porque varia entre HTTP privado/ZeroTier e terminação HTTPS; não depende simplesmente de produção/desenvolvimento.

A ferramenta de PoC aceita ainda `VIDEO_POC_API_URL`, opcional e específico de diagnóstico, sem incluí-lo no `.env.example`. Não existe override da porta interna do backend: servidor, Docker, Nginx e healthchecks continuam em **3030**. Testes HTTP injetam a porta ao executar `createApp()`.

Em produção, `ADMIN_PASSWORD` e `JWT_SECRET` são obrigatórios. O exemplo não fornece senha ou segredo de produção. Nenhuma credencial é copiada para settings, respostas REST ou frontend.

## Armazenamento

```dotenv
DATA_PATH=./data
```

Caminhos relativos são resolvidos a partir de `apps/server`, tanto no TypeScript quanto no JavaScript compilado, independentemente do cwd. São derivados `database/soundbot.sqlite`, `sounds`, `identity`, `videos` e `video-thumbnails`. O diretório local continua `apps/server/data`; no container, `/app/apps/server/data`. Os volumes e arquivos existentes não são movidos nem recriados nesta refatoração.

`DATABASE_PATH`, `SOUNDS_PATH`, `IDENTITY_PATH`, `VIDEOS_PATH` e `VIDEO_THUMBNAILS_PATH` são aceitos somente na fronteira de migração para identificar uma raiz legada compatível quando `DATA_PATH` está ausente. Caminhos divergentes ou um banco com nome não canônico causam erro explícito em vez de criar silenciosamente outro banco. Uma instalação assim deve manter os caminhos antigos até planejar a migração; não apague seu banco para resolver o erro.

## Constantes

- Servidor: `SERVER_PORT=3030`.
- TeamSpeak: `TS_AUTO_RECONNECT=true`, `TS_QUERY_PROTOCOL="ssh"`, polling padrão de 5 segundos.
- Música: `YTDLP_PATH="yt-dlp"`, busca 10, busca no chat 5, fila 200 e playlist 200.
- Vídeo: uma transmissão simultânea, busca 10.
- Storage: nomes dos cinco diretórios e do arquivo SQLite.

O executável yt-dlp é encontrado pelo PATH, inclusive no virtualenv já usado pelo Docker. Testes do executor recebem o binário por injeção, e o teste de pré-buffer usa um executável controlado no PATH. Não há mais necessidade de `YTDLP_PATH` no ambiente da aplicação.

Desconexões manuais e por inatividade mantêm a intenção `desired=false`; a constante de reconexão não reativa uma conexão encerrada intencionalmente. Os testes existentes de gerenciamento automático permanecem aplicáveis.

O polling já era editável pela API e podia estar persistido. Para não quebrar esse contrato ou descartar instalações existentes, o valor constante de 5 segundos é o padrão; valores já persistidos e alterações pela API de auto-channel permanecem suportados.

## Defaults operacionais

| Domínio            | Defaults                                               |
| ------------------ | ------------------------------------------------------ |
| Soundboard         | cooldown global 3 s, upload 20 MB, duração 300 s       |
| Música             | busca 8 s, streaming 30 s                              |
| Vídeo              | upload 2048 MB, buffer 2 s, busca 10 s, streaming 30 s |
| Qualidade de vídeo | 1280×720, 30 FPS, vídeo 2000 kbps, áudio 128 kbps      |

`StreamingQuality` agrupa largura, altura, FPS e bitrates, sem novos perfis. Limites numéricos são validados. Valores operacionais legados são preservados em um snapshot interno de compatibilidade (`configuration.operational`), sem endpoint de edição e sem expor novas opções administrativas. Em instalações novas, os valores vêm dos defaults em código. O cooldown global já não era aplicado pelo executor legado; a refatoração não acrescenta uma nova restrição de execução a comandos existentes.

## Migração e persistência

A tabela `settings` existente é reutilizada. Não há alteração de schema, exclusão de tabelas ou recriação do banco. A migração de dados é transacional, idempotente e identificada por `configuration.version=1`.

Precedência de cada preferência:

1. Registro já persistido (`app.<campo>`; valores antigos de `music_volume` e `auto_channel` são respeitados).
2. Valor legado do `.env`, apenas na primeira inicialização.
3. Default tipado do domínio.

A inicialização usa inserção condicional e nunca substitui registros existentes. `configuration.autoDefaults` conserva campos legados ausentes de um JSON parcial antigo, sem reescrever esse JSON. Os defaults operacionais têm snapshot de compatibilidade para não descartar limites personalizados ao limpar o `.env`.

| Variáveis retiradas do ambiente                                                              | Campo persistido                                                                    |
| -------------------------------------------------------------------------------------------- | ----------------------------------------------------------------------------------- |
| `TS_BOT_NAME`, `TS_DEFAULT_CHANNEL`                                                          | `botName`, `channel`                                                                |
| `DEFAULT_VOLUME`, `COMMAND_PREFIX`                                                           | `volume`, `prefix`                                                                  |
| `TTS_ENABLED`, `TTS_PROVIDER`, `TTS_LANGUAGE`                                                | `ttsEnabled`, `ttsProvider`, `ttsLanguage`                                          |
| `MUSIC_ENABLED`, `MUSIC_DEFAULT_VOLUME`                                                      | `musicEnabled`, `musicVolume`                                                       |
| `YOUTUBE_ENABLED`, `YOUTUBE_MUSIC_ENABLED`                                                   | `youtubeEnabled`, `youtubeMusicEnabled`                                             |
| `SPOTIFY_ENABLED`, `SPOTIFY_MARKET`                                                          | `spotifyEnabled`, `spotifyMarket`                                                   |
| `VIDEO_ENABLED`, `VIDEO_LOCAL_ENABLED`, `VIDEO_YOUTUBE_ENABLED`, `VIDEO_MAX_STORAGE_SIZE_GB` | `videoEnabled`, `videoLocalEnabled`, `videoYoutubeEnabled`, `videoMaxStorageSizeGb` |
| `AUTO_CHANNEL_*`                                                                             | JSON `auto_channel` já existente                                                    |

Os demais nomes retirados de `.env.example` são os cinco caminhos antigos e os nomes de constantes/defaults descritos acima (`SERVER_PORT`, `TS_AUTO_RECONNECT`, `AUTO_CHANNEL_POLL_INTERVAL_SECONDS`, `YTDLP_PATH`, `MUSIC_SEARCH_LIMIT`, `MUSIC_SEARCH_CHAT_LIMIT`, `MUSIC_MAX_QUEUE_SIZE`, `MUSIC_MAX_PLAYLIST_SIZE`, `VIDEO_MAX_CONCURRENT_STREAMS`, `VIDEO_SEARCH_LIMIT`, `GLOBAL_COOLDOWN_SECONDS`, `MAX_UPLOAD_SIZE_MB`, `MAX_AUDIO_DURATION_SECONDS`, `MUSIC_SEARCH_TIMEOUT_SECONDS`, `MUSIC_STREAM_TIMEOUT_SECONDS`, `VIDEO_MAX_UPLOAD_SIZE_MB`, `VIDEO_DEFAULT_WIDTH`, `VIDEO_DEFAULT_HEIGHT`, `VIDEO_DEFAULT_FPS`, `VIDEO_DEFAULT_BITRATE_KBPS`, `VIDEO_AUDIO_BITRATE_KBPS`, `VIDEO_BUFFER_SECONDS`, `VIDEO_SEARCH_TIMEOUT_SECONDS`, `VIDEO_STREAM_TIMEOUT_SECONDS`). `TS_QUERY_PROTOCOL` permanece pela exceção de infraestrutura descrita acima.

Na atualização de outra instalação, inicialize primeiro com o `.env` antigo e confirme o sucesso antes de limpar as variáveis legadas. Dados ausentes/inválidos causam erro sem sobrescrever configurações existentes. Não substitua o `.env` de uma instalação antes dessa primeira migração.

## APIs administrativas

- `GET /api/settings`: mantém os campos existentes (`botName`, `host`, `port`, `channel`, `volume`, `musicVolume`, `prefix`, limites) e acrescenta os campos persistidos da tabela acima. Nunca retorna credenciais.
- `PATCH /api/settings`: aceita um objeto parcial somente com os 17 campos administrativos validados. Exemplo: `{ "botName": "SoundBot", "prefix": "!pentelho", "musicVolume": 20, "videoEnabled": true }`. Campos desconhecidos, incluindo senhas/tokens, retornam 400. Login é obrigatório, e alterações exigem papel `admin`.
- `GET/PATCH /api/auto-channel/settings`: conserva o contrato anterior e os temporizadores do gerenciador; alterações também exigem administrador.
- Os endpoints atuais de volume continuam existindo e passam a salvar os respectivos defaults administrativos.

Prefixo, flags de novos pedidos e volume usam os settings atualizados. Uma alteração de nome/canal padrão ou seleção do driver de vídeo passa a valer na próxima conexão do bot; reconecte-o explicitamente. Não interrompemos uma reprodução existente para aplicar flags de disponibilidade. Alterações nas credenciais de infraestrutura continuam exigindo reinício do processo.

O mock GET de settings acompanha os campos públicos e continua identificado por `debugMock`; não foi adicionado um fallback fictício de sucesso ao novo PATCH administrativo. A página existente não foi redesenhada: apenas o texto que orientava editar preferências no `.env` foi corrigido. Os serviços existentes de mídia, comandos, FFmpeg, yt-dlp, providers e fila continuam sendo reutilizados.

## Arquivos afetados

O `.env` local foi atualizado e permanece ignorado pelo Git. Os arquivos de implementação, testes e documentação desta refatoração são:

```text
.env.example
README.soundbot.md
apps/server/AUTO_CHANNEL.md
apps/server/src/app.ts
apps/server/src/auto-channel.ts
apps/server/src/config/constants/music.constants.ts
apps/server/src/config/constants/server.constants.ts
apps/server/src/config/constants/storage.constants.ts
apps/server/src/config/constants/teamspeak.constants.ts
apps/server/src/config/constants/video.constants.ts
apps/server/src/config/defaults/music.defaults.ts
apps/server/src/config/defaults/soundboard.defaults.ts
apps/server/src/config/defaults/teamspeak.defaults.ts
apps/server/src/config/defaults/tts.defaults.ts
apps/server/src/config/defaults/video.defaults.ts
apps/server/src/config/env.ts
apps/server/src/config/environment.ts
apps/server/src/config/index.ts
apps/server/src/config/legacy.ts
apps/server/src/config/operational.ts
apps/server/src/config/settings.ts
apps/server/src/config/video.ts
apps/server/src/infrastructure/database/connection.ts
apps/server/src/main.ts
apps/server/src/modules/audio/audio-pipeline.ts
apps/server/src/modules/audio/playback.ts
apps/server/src/modules/auth/auth-service.ts
apps/server/src/modules/music/providers/music-providers.ts
apps/server/src/modules/settings/repositories/settings-repository.ts
apps/server/src/modules/settings/services/settings-service.ts
apps/server/src/modules/teamspeak/chat-handler.ts
apps/server/src/modules/teamspeak/teamspeak.ts
apps/server/src/modules/video/poc.ts
apps/server/src/modules/video/providers/youtube-video-provider.ts
apps/server/src/modules/video/services/video-rtp-source.ts
apps/server/src/transports/http/auth-routes.ts
apps/server/src/transports/http/music-routes.ts
apps/server/src/transports/http/settings-routes.ts
apps/server/tests/auth.test.js
apps/server/tests/auth.test.ts
apps/server/tests/auto-channel.test.ts
apps/server/tests/configuration.test.ts
apps/server/tests/music.test.ts
apps/server/tests/playback-prebuffer.test.ts
apps/server/tests/server-query.test.ts
apps/server/tests/settings-api.test.ts
apps/server/tests/storage-paths.test.ts
apps/server/tests/video-library.test.ts
apps/web/src/mocks/mockApi.ts
apps/web/src/pages/settings/index.tsx
docs/configuration.md
docs/video-api.md
```

Alterações concorrentes no `AGENTS.md` e na skill de frontend foram preservadas; não são mudanças de arquitetura de configuração feitas por esta tarefa.

## Persistência no Docker e recriação dos containers

O Compose usa um **bind mount**, não um volume anônimo:

| Local                               | Caminho                                           |
| ----------------------------------- | ------------------------------------------------- |
| Host (Raspberry ou desenvolvimento) | `apps/server/data/` junto ao `docker-compose.yml` |
| Container                           | `/app/apps/server/data/`                          |
| SQLite no host                      | `apps/server/data/database/soundbot.sqlite`       |
| SQLite no container                 | `/app/apps/server/data/database/soundbot.sqlite`  |

O Compose fixa `DATA_PATH=/app/apps/server/data`, com precedência sobre o `.env` do host. O Dockerfile usa o mesmo padrão e o entrypoint prepara esse diretório e corrige sua propriedade antes de executar como `node`. Fora do Docker, `.env` continua com `DATA_PATH=./data`, relativo a `apps/server`.

O comando habitual pode continuar sendo usado:

```sh
docker compose build --no-cache --pull && docker compose up -d --force-recreate
```

Build sem cache, atualização da imagem e recriação do container não apagam os arquivos do bind mount. O banco, WAL/SHM, sons, vídeos e identidade ficam no host, fora da imagem. É necessário executar o Compose a partir da mesma instalação: copiar o repositório para outra pasta não copia os dados ignorados pelo Git. `create_host_path: false` impede que uma pasta inexistente seja criada silenciosamente e apresentada como armazenamento vazio; em um clone normal, os `.gitkeep` mantêm a estrutura inicial.

Confira o caminho efetivamente usado pelo backend e a origem do mount, sem listar credenciais:

```sh
docker compose exec teamspeak-soundbot-server node --input-type=module -e 'const { env } = await import("./apps/server/dist/config/environment.js"); console.log(env.db)'
docker inspect "$(docker compose ps -q teamspeak-soundbot-server)" --format '{{json .Mounts}}'
```

Se uma versão anterior gravava em `/app/data` **fora do mount**, preserve o container antigo antes de recriá-lo. Pare somente o backend e copie a pasta inteira do banco para backup; isso também preserva os arquivos WAL/SHM quando presentes:

```sh
docker compose stop teamspeak-soundbot-server
soundbot_backup_dir="./soundbot-database-backup-$(date +%Y%m%d-%H%M%S)"
mkdir -p "$soundbot_backup_dir"
docker compose cp teamspeak-soundbot-server:/app/data/database "$soundbot_backup_dir/"
```

Use esse caminho de origem somente se a inspeção confirmou a localização legada. Restaure o banco para `apps/server/data/database/` com o backend parado, após conferir o conteúdo do backup e sem sobrepor um banco existente sem revisão. O entrypoint recusa criar outro SQLite quando encontra um banco legado acessível em `/app/data` e nenhum banco no destino; não move nem substitui dados automaticamente. Dados que estavam apenas em um container já removido não são recuperados por esta correção.

Um teste automatizado executa o entrypoint em dois processos distintos, grava e reabre um SQLite real em modo WAL, verifica a mesma identidade do arquivo (inode) e preservação de som/identidade. Outro verifica que a correção de propriedade aponta para o diretório configurado e que a aplicação é iniciada através de `gosu node` quando necessário. A recriação completa via Docker deve ser validada com um daemon disponível.

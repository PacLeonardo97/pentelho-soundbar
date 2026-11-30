# Implementação de Music Player — TeamSpeak 6 Soundbot

Quero expandir o projeto existente, adicionando funcionalidades de Music Bot com integração ao YouTube, YouTube Music e Spotify.

## 1. Contexto do projeto

O projeto já está implementado e funcionando em um Raspberry Pi 5 ARM64, utilizando:

- Backend em Node.js e TypeScript.
- Frontend em React e TypeScript.
- SQLite3.
- FFmpeg.
- Opus.
- WebSocket.
- Docker e Docker Compose.
- Biblioteca `@echosixhiya/teamspeak-client`.
- Servidor TeamSpeak 6 existente.

Atualmente, o bot consegue conectar-se ao TeamSpeak 6, entrar em canais, reproduzir arquivos MP3 e executar comandos personalizados.

Antes de implementar, analise toda a estrutura existente e reutilize os serviços, componentes, padrões arquiteturais e dependências disponíveis.

Não recrie o projeto.

## 2. Restrições obrigatórias

- Preserve todas as funcionalidades existentes.
- Não substitua a biblioteca de comunicação com o TeamSpeak.
- Não altere a configuração de rede Docker existente.
- Não altere a configuração de conexão com o TeamSpeak.
- Preserve os volumes persistentes.
- Preserve os registros existentes no SQLite3.
- Mantenha compatibilidade com ARM64 e AMD64.
- Mantenha os comandos personalizados de reprodução de MP3 funcionando.
- Reutilize o pipeline de transmissão de áudio existente.
- Não introduza serviços externos desnecessários.
- Não implemente funcionalidades fictícias ou mockadas em produção.

## 3. Integrações

### YouTube e YouTube Music

Utilize o yt-dlp como ferramenta de integração, quando a extração e reprodução forem autorizadas.

Repositório oficial:

https://github.com/yt-dlp/yt-dlp

Implemente suporte para:

- Pesquisa pelo nome da música.
- Pesquisa pelo nome do artista.
- Pesquisa combinando artista e música.
- Links de vídeos do YouTube.
- Links do YouTube Music.
- Links encurtados `youtu.be`.
- Links de playlists.
- Obtenção de metadados.
- Título.
- Artista ou canal.
- Duração.
- Thumbnail.
- Streaming de áudio.
- Importação de playlists.

Priorize streaming diretamente para o FFmpeg, sem baixar permanentemente os arquivos de áudio.

Utilize a versão de áudio adequada para transmissão ao TeamSpeak, evitando baixar ou processar vídeo desnecessariamente.

Trate erros de indisponibilidade, restrições regionais, conteúdos privados e falhas do provedor. Não implemente mecanismos para contornar DRM ou restrições de acesso.

### Spotify

Utilize a API oficial do Spotify para pesquisa e obtenção de metadados.

Documentação:

https://developer.spotify.com/documentation/web-api

Implemente suporte para:

- Pesquisa de músicas.
- Pesquisa de artistas.
- Pesquisa de álbuns.
- Links de músicas.
- Links de álbuns.
- Links de playlists, quando permitido pela API.
- Nome da música.
- Artista.
- Álbum.
- Duração.
- Capa.
- Identificador Spotify.

A API do Spotify não disponibiliza áudio bruto para retransmissão no TeamSpeak.

Portanto, utilize o Spotify como provedor de pesquisa e metadados. Quando o usuário solicitar a reprodução, procure uma versão correspondente em uma fonte de áudio cuja reprodução seja autorizada e permitida pelos termos aplicáveis.

Exemplo de correspondência:

1. Usuário informa um link do Spotify.
2. Backend obtém nome, artista e duração.
3. Backend pesquisa uma versão correspondente em uma fonte de áudio compatível.
4. Backend compara título, artista e duração.
5. Backend seleciona o resultado mais relevante.
6. Caso exista ambiguidade, permite que o usuário escolha o resultado.
7. Backend adiciona a música à fila.
8. O bot transmite o áudio para o TeamSpeak.

Não utilize Spotify como fonte direta de áudio, não contorne DRM e não implemente integrações que violem as restrições da plataforma.

Valide as permissões e limitações atuais da API do Spotify antes de implementar.

## 4. Arquitetura de provedores

Implemente uma arquitetura extensível de provedores de música.

Exemplo conceitual:

```typescript
interface MusicProvider {
  readonly name: string;

  supportsUrl(url: string): boolean;

  search(query: string, options?: SearchOptions): Promise<MusicSearchResult[]>;

  resolve(url: string): Promise<MusicTrack>;

  getPlaylist(url: string): Promise<MusicTrack[]>;
}

interface AudioSourceProvider {
  resolveAudio(track: MusicTrack): Promise<AudioSource>;
}
```

Implemente os provedores:

- `YouTubeProvider`
- `YouTubeMusicProvider`
- `SpotifyProvider`

Separe a responsabilidade de obtenção de metadados da responsabilidade de obtenção e transmissão do áudio.

Utilize uma estrutura semelhante a:

```text
modules/music/
├── providers/
│   ├── music-provider.interface.ts
│   ├── audio-source-provider.interface.ts
│   ├── youtube.provider.ts
│   ├── youtube-music.provider.ts
│   └── spotify.provider.ts
├── services/
│   ├── music-search.service.ts
│   ├── music-resolver.service.ts
│   ├── music-matching.service.ts
│   ├── music-playback.service.ts
│   ├── music-queue.service.ts
│   └── music-playlist.service.ts
├── repositories/
├── controllers/
├── routes/
├── schemas/
└── types/
```

Adapte essa estrutura aos padrões já existentes no projeto.

## 5. Pesquisa de músicas

Implemente um mecanismo unificado de pesquisa que aceite texto ou URL.

Exemplos de entrada:

```text
Linkin Park Numb
Daft Punk Get Lucky
Eminem Lose Yourself
https://www.youtube.com/watch?v=...
https://music.youtube.com/watch?v=...
https://youtu.be/...
https://open.spotify.com/track/...
https://open.spotify.com/playlist/...
```

O backend deverá identificar automaticamente se a entrada é:

- Texto para pesquisa.
- Link do YouTube.
- Link do YouTube Music.
- Link do Spotify.
- Link de playlist.
- Link inválido ou não suportado.

Permita selecionar o provedor da pesquisa:

- Todos.
- YouTube.
- YouTube Music.
- Spotify.

Cada resultado deverá retornar:

- ID.
- Título.
- Artista.
- Álbum, quando disponível.
- Duração.
- Thumbnail.
- Provedor.
- URL original.
- Disponibilidade de reprodução.
- Tipo de conteúdo.

Não execute automaticamente uma música ao pesquisar pelo frontend. Apresente os resultados para o usuário escolher.

Ao informar diretamente um link de música, permita reproduzir ou adicionar à fila.

## 6. Comandos pelo TeamSpeak

Adicione os seguintes comandos:

| Comando               | Funcionalidade                     |
| --------------------- | ---------------------------------- |
| `!play <nome ou URL>` | Pesquisa e reproduz uma música     |
| `!search <nome>`      | Pesquisa músicas                   |
| `!select <número>`    | Seleciona um resultado da pesquisa |
| `!playlist <URL>`     | Importa uma playlist para a fila   |
| `!pause`              | Pausa a reprodução                 |
| `!resume`             | Continua a reprodução              |
| `!skip`               | Pula para a próxima música         |
| `!previous`           | Reproduz a música anterior         |
| `!stop`               | Interrompe a reprodução            |
| `!queue`              | Exibe a fila                       |
| `!clearqueue`         | Limpa a fila                       |
| `!nowplaying`         | Exibe a música atual               |
| `!shuffle`            | Embaralha a fila                   |
| `!repeat`             | Altera o modo de repetição         |
| `!seek <tempo>`       | Altera a posição da reprodução     |
| `!volume <0-100>`     | Ajusta o volume                    |

Exemplos:

```text
!play Linkin Park Numb
!play https://www.youtube.com/watch?v=...
!play https://open.spotify.com/track/...
!search Daft Punk
!select 2
!playlist https://open.spotify.com/playlist/...
!seek 01:30
!volume 40
```

Ao pesquisar pelo chat, retorne até cinco resultados numerados.

Armazene temporariamente os resultados por usuário, permitindo selecionar uma música sem interferir na pesquisa de outros usuários.

Preserve os prefixos configuráveis existentes.

Caso já exista um comando `!play` para arquivos MP3 locais, mantenha sua compatibilidade. Priorize a resolução de sons cadastrados quando houver correspondência exata e utilize a pesquisa de músicas nos demais casos.

## 7. Frontend — Music Player

Adicione uma nova página chamada `Music Player` na sidebar existente.

Mantenha o design, tema, componentes e identidade visual atuais.

### Pesquisa

Adicione:

- Campo de pesquisa por nome ou URL.
- Seletor de provedor.
- Botão de pesquisa.
- Indicador de carregamento.
- Tratamento de erros.
- Lista de resultados.
- Paginação ou carregamento progressivo.

Cada resultado deverá apresentar:

- Thumbnail.
- Nome da música.
- Artista.
- Álbum.
- Duração.
- Plataforma de origem.
- Botão para reproduzir imediatamente.
- Botão para adicionar à fila.
- Botão para adicionar aos favoritos.
- Botão para adicionar a uma playlist.

### Player

Crie um player persistente na interface contendo:

- Capa da música.
- Título.
- Artista.
- Plataforma de origem.
- Fonte efetiva do áudio.
- Tempo atual.
- Duração total.
- Barra de progresso.
- Play e pause.
- Stop.
- Próxima música.
- Música anterior.
- Controle de volume.
- Shuffle.
- Repeat.

O player deverá controlar a reprodução no TeamSpeak, e não apenas reproduzir áudio localmente no navegador.

### Fila de reprodução

Permita:

- Visualizar músicas na fila.
- Reordenar por drag and drop.
- Remover músicas.
- Limpar a fila.
- Embaralhar.
- Reproduzir uma música específica.
- Visualizar duração total da fila.
- Visualizar quem solicitou cada música.
- Visualizar a origem da solicitação.

### Playlists

Permita:

- Criar playlists próprias.
- Editar playlists.
- Excluir playlists.
- Adicionar músicas.
- Remover músicas.
- Reordenar músicas.
- Importar playlists do YouTube.
- Importar playlists do Spotify, quando permitido.
- Adicionar uma playlist inteira à fila.

### Favoritos

Permita salvar músicas favoritas e reproduzi-las posteriormente.

### Histórico

Exiba:

- Música.
- Artista.
- Provedor.
- Usuário solicitante.
- Data e horário.
- Duração.
- Status.
- Motivo de falha, quando aplicável.

## 8. SQLite3

Crie novas migrations sem excluir ou modificar destrutivamente os dados existentes.

### Tabela `music_tracks`

- `id`
- `provider`
- `provider_track_id`
- `title`
- `artist`
- `album`
- `duration_ms`
- `thumbnail_url`
- `original_url`
- `resolved_provider`
- `resolved_track_id`
- `resolved_url`
- `created_at`
- `updated_at`

### Tabela `music_playlists`

- `id`
- `name`
- `description`
- `thumbnail_url`
- `source_provider`
- `source_url`
- `created_at`
- `updated_at`

### Tabela `music_playlist_tracks`

- `id`
- `playlist_id`
- `track_id`
- `position`
- `created_at`

### Tabela `music_favorites`

- `id`
- `user_id`
- `track_id`
- `created_at`

### Tabela `music_queue`

- `id`
- `track_id`
- `position`
- `requested_by`
- `source`
- `status`
- `created_at`

### Tabela `music_playback_history`

- `id`
- `track_id`
- `requested_by`
- `source`
- `channel_id`
- `status`
- `error_message`
- `started_at`
- `finished_at`

Utilize foreign keys, índices, constraints e transações.

Não armazene permanentemente URLs temporárias de streaming, pois elas podem expirar. Resolva a fonte de áudio no momento da reprodução.

Não armazene arquivos completos de música no SQLite.

Respeite as regras de armazenamento e retenção de metadados de cada provedor.

## 9. Processamento de áudio

Reutilize o serviço de áudio existente.

O fluxo deverá ser:

```text
Music Provider
    ↓
Audio Source Resolver
    ↓
Audio Stream
    ↓
FFmpeg
    ↓
Opus
    ↓
TeamSpeak Client
    ↓
TeamSpeak 6
```

Implemente:

- Streaming de áudio.
- Controle de volume.
- Pause e resume.
- Seek, quando suportado pela fonte.
- Cancelamento de reprodução.
- Gerenciamento de processos FFmpeg e yt-dlp.
- Backpressure.
- Timeout.
- Retry limitado.
- Tratamento de streams interrompidos.
- Limpeza de processos órfãos.
- Transição automática para a próxima música.

Não carregue músicas inteiras na memória.

Não mantenha processos FFmpeg ou yt-dlp ativos após interromper a reprodução.

## 10. Integração com o Soundboard existente

O Music Player e o Soundboard deverão funcionar em conjunto.

Quando uma música estiver tocando e um usuário executar um comando personalizado de MP3, implemente três comportamentos configuráveis:

### Ducking

- Reduzir temporariamente o volume da música.
- Reproduzir o efeito sonoro.
- Restaurar o volume original após o efeito.

### Pause

- Pausar a música.
- Reproduzir o efeito sonoro.
- Continuar a música da posição anterior.

### Queue

- Adicionar o efeito sonoro à fila de reprodução.

Utilize o modo Ducking como padrão, desde que o pipeline existente suporte mixagem corretamente.

Caso seja necessário implementar mixagem, utilize um único fluxo de saída de áudio para o TeamSpeak, evitando transmitir dois fluxos Opus independentes pelo mesmo cliente.

Não interrompa definitivamente a música ao executar um comando personalizado.

## 11. API REST

Adicione endpoints seguindo os padrões existentes.

### Pesquisa e resolução

```text
GET  /api/music/providers
GET  /api/music/search
POST /api/music/resolve
```

### Reprodução

```text
GET  /api/music/playback/status
POST /api/music/playback/play
POST /api/music/playback/pause
POST /api/music/playback/resume
POST /api/music/playback/stop
POST /api/music/playback/skip
POST /api/music/playback/previous
POST /api/music/playback/seek
POST /api/music/playback/volume
POST /api/music/playback/shuffle
POST /api/music/playback/repeat
```

### Fila

```text
GET    /api/music/queue
POST   /api/music/queue
DELETE /api/music/queue
DELETE /api/music/queue/:id
PATCH  /api/music/queue/reorder
```

### Playlists

```text
GET    /api/music/playlists
POST   /api/music/playlists
POST   /api/music/playlists/import
GET    /api/music/playlists/:id
PATCH  /api/music/playlists/:id
DELETE /api/music/playlists/:id
POST   /api/music/playlists/:id/tracks
DELETE /api/music/playlists/:id/tracks/:trackId
PATCH  /api/music/playlists/:id/reorder
POST   /api/music/playlists/:id/play
```

### Favoritos e histórico

```text
GET    /api/music/favorites
POST   /api/music/favorites
DELETE /api/music/favorites/:id
GET    /api/music/history
```

Evite duplicar serviços de reprodução existentes. Os novos endpoints deverão reutilizar o pipeline compartilhado.

Atualize a documentação Swagger/OpenAPI.

## 12. WebSocket

Adicione eventos para sincronização em tempo real:

```text
music.playback.started
music.playback.paused
music.playback.resumed
music.playback.progress
music.playback.finished
music.playback.stopped
music.playback.error
music.track.changed
music.queue.updated
music.volume.changed
music.shuffle.changed
music.repeat.changed
music.playlist.created
music.playlist.updated
music.playlist.deleted
music.favorite.added
music.favorite.removed
```

Todos os usuários conectados à interface deverão visualizar o mesmo estado de reprodução.

O backend deverá ser a fonte de verdade para a fila, progresso, volume e estado do player.

## 13. Docker

Atualize somente o Dockerfile do backend para instalar o yt-dlp e suas dependências necessárias.

Garanta:

- Compatibilidade ARM64 e AMD64.
- Versão do yt-dlp configurável ou fixada.
- Suporte ao FFmpeg e FFprobe.
- Runtime JavaScript compatível com os requisitos atuais do yt-dlp.
- Instalação reproduzível.
- Execução sem privilégios administrativos.
- Limpeza de arquivos temporários.

Não altere a rede Docker existente.

Preserve a comunicação interna com o servidor TeamSpeak através de:

```env
TS_HOST=teamspeak-server
TS_PORT=9987
```

Não substitua esse endereço pelo domínio público.

Não altere o Dockerfile do frontend, a menos que exista uma necessidade técnica comprovada.

O projeto deverá continuar iniciando através de:

```bash
docker compose up -d --build
```

## 14. Variáveis de ambiente

Adicione ao `.env.example`:

```env
MUSIC_ENABLED=true

YOUTUBE_ENABLED=true
YOUTUBE_MUSIC_ENABLED=true
YTDLP_PATH=/usr/local/bin/yt-dlp

SPOTIFY_ENABLED=false
SPOTIFY_CLIENT_ID=
SPOTIFY_CLIENT_SECRET=
SPOTIFY_MARKET=BR

MUSIC_SEARCH_LIMIT=20
MUSIC_SEARCH_CHAT_LIMIT=5
MUSIC_SEARCH_TIMEOUT_SECONDS=30
MUSIC_STREAM_TIMEOUT_SECONDS=30
MUSIC_MAX_QUEUE_SIZE=200
MUSIC_MAX_PLAYLIST_SIZE=200
MUSIC_DEFAULT_VOLUME=40

MUSIC_DUCKING_ENABLED=true
MUSIC_DUCKING_VOLUME=15
MUSIC_DUCKING_FADE_MS=300
MUSIC_SOUNDBOARD_MODE=ducking
```

Adapte os nomes e valores aos padrões do projeto.

O Spotify deverá ser opcional. A ausência de credenciais do Spotify não poderá impedir a inicialização do backend ou a utilização do YouTube e do Soundboard.

Implemente cache e renovação dos tokens da API do Spotify.

## 15. Segurança e desempenho

Implemente:

- Validação de URLs.
- Allowlist de domínios suportados.
- Proteção contra SSRF.
- Proteção contra command injection.
- Rate limiting de pesquisas.
- Cache temporário de resultados.
- Limites de playlists.
- Limites de fila.
- Timeout de processos externos.
- Cancelamento de operações.
- Controle de concorrência.
- Tratamento de rate limits dos provedores.
- Proteção das credenciais do Spotify.
- Logs estruturados.

Utilize `spawn` ou equivalente com argumentos separados e sem execução através de shell.

Não permita que entradas fornecidas pelo usuário sejam interpretadas como argumentos arbitrários do yt-dlp ou FFmpeg.

Otimize a utilização de CPU, memória e armazenamento para execução no Raspberry Pi 5.

## 16. Testes

Implemente testes para:

- Identificação automática de URLs.
- Pesquisa por nome.
- Pesquisa por artista.
- Resolução de links do YouTube.
- Resolução de links do YouTube Music.
- Resolução de links do Spotify.
- Correspondência de músicas entre provedores.
- Importação de playlists.
- Persistência SQLite3.
- Gerenciamento de fila.
- Pause e resume.
- Skip e stop.
- Seek.
- Controle de volume.
- Ducking.
- Compatibilidade com comandos personalizados existentes.
- Cancelamento de processos.
- Tratamento de erros externos.
- Proteção contra URLs maliciosas.
- Sincronização WebSocket.

Execute lint, typecheck, testes e build do projeto.

Não considere uma integração validada apenas porque os testes mockados passaram.

## 17. Critérios de aceitação

A implementação deverá permitir:

1. Pesquisar uma música pelo nome através do frontend.
2. Pesquisar uma música pelo nome através do chat do TeamSpeak.
3. Pesquisar músicas utilizando YouTube, YouTube Music e Spotify.
4. Inserir um link do YouTube e reproduzir seu áudio quando autorizado.
5. Inserir um link do YouTube Music e reproduzir seu áudio quando autorizado.
6. Inserir um link do Spotify, resolver seus metadados e encontrar uma fonte de áudio compatível, quando permitido.
7. Adicionar músicas à fila.
8. Importar playlists.
9. Criar playlists próprias.
10. Salvar músicas favoritas.
11. Controlar a reprodução através do frontend.
12. Controlar a reprodução através do chat do TeamSpeak.
13. Executar comandos personalizados de MP3 durante a reprodução de músicas.
14. Persistir playlists, favoritos e histórico no SQLite3.
15. Executar o projeto no Raspberry Pi ARM64.
16. Preservar todas as funcionalidades anteriores.

## 18. Instruções finais

Analise primeiro o código existente.

Implemente incrementalmente, seguindo esta ordem:

1. Arquitetura de provedores.
2. Pesquisa e resolução do YouTube.
3. Streaming de áudio para o TeamSpeak.
4. Integração com Spotify.
5. Fila e controles de reprodução.
6. Persistência SQLite3.
7. Comandos do TeamSpeak.
8. Interface Music Player.
9. Integração com Soundboard e Ducking.
10. Docker, testes e documentação.

Atualize o README com as instruções para configurar as credenciais do Spotify e utilizar as novas funcionalidades.

Não modifique arquivos não relacionados sem necessidade.

Ao finalizar, apresente:

- Funcionalidades implementadas.
- Arquivos criados.
- Arquivos modificados.
- Novas dependências.
- Migrations adicionadas.
- Variáveis de ambiente necessárias.
- Resultado dos testes.
- Limitações conhecidas.
- Instruções para atualizar o projeto no Raspberry Pi.

Não entregue apenas um planejamento. Implemente efetivamente as funcionalidades no repositório existente.

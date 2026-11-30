# Video API — biblioteca e screen sharing headless experimental

## Screen sharing — implementação e validação atual

O bloqueio fixo foi substituído por sinalização real `Streams` (`@honeybbq/teamspeak@1.0.0-beta.32`) e WebRTC `werift@0.29.1`. Com `videoEnabled=true`, o wrapper do bot usa HoneyBBQ na mesma identidade e em uma única conexão de voz. Com vídeo desabilitado, mantém `@echosixhiya/teamspeak-client`. Não há segundo bot ou interceptação do transporte interno. Um teste confirma que a identidade persistida do SDK anterior é importada sem alteração.

O servidor deve anunciar `STREAM_P2P`. `Streams.publish` aguarda a confirmação do servidor e trata pedidos de espectadores. Cada espectador recebe um peer WebRTC com áudio Opus e vídeo VP8; o SDP contém áudio antes de vídeo, inclusive para arquivos sem áudio (silêncio gerado). Somente usuários visíveis no mesmo canal são aceitos, com limite de oito peers. A mídia local ou as fontes HTTPS progressivas do YouTube são lidas por FFmpeg em tempo real, encaminhada por RTP em sockets de loopback e criptografada como SRTP pelo werift. O áudio não é duplicado no canal de voz.

A reprodução começa após um espectador conectar ICE/DTLS, e `PLAYING` só é emitido após pacotes de vídeo serem encaminhados. Enquanto não há espectador, permanece `CONNECTING`. Progresso é calculado pelos timestamps RTP. `GET /videos/player` usa estados maiúsculos; eventos `video:state` usam lowercase para compatibilidade com o frontend existente. `video:progress` inclui `videoId`, `position` e `duration`. A política de exclusividade retorna 409 se música/soundboard já estiver reproduzindo; durante vídeo, novas reproduções de áudio retornam 409. Não interrompe áudio existente silenciosamente.

Validação executada: FFmpeg e dois peers werift reais em sockets locais, com áudio e vídeo recebidos por SRTP, além da preservação de identidade. **Isso ainda não é confirmação visual/audível no cliente oficial do TS6.** A negociação específica com o servidor TS6 e o cliente oficial precisa ser confirmada na instalação do usuário. O protocolo é experimental e dependente da versão do TS6.

[Documentação de Streams](https://honeybbq.github.io/teamspeak-js/docs/streams/) e [werift](https://github.com/shinyoshiaki/werift-webrtc). Mantenha o bot e espectadores em uma rede ICE alcançável. Para redes distintas, configure STUN/TURN pelos envs existentes. Nenhuma porta pública ou regra de firewall foi aberta. TURN/ICE externo ainda precisa de teste no ambiente real.

### Como executar a PoC real pelo backend

1. Envie `PATCH /api/settings` com `{ "videoEnabled": true, "videoLocalEnabled": true }` autenticado como administrador e reconecte o bot para selecionar o driver de screen sharing.
2. Conecte o bot ao TS6. Pare música/soundboard antes de iniciar o vídeo.
3. Envie um MP4 e use Play no site; ou execute na raiz `node --env-file=.env --import tsx apps/server/src/modules/video/poc.ts /caminho/local.mp4` (backend já iniciado). `VIDEO_POC_API_URL` pode definir a URL do backend; padrão `http://127.0.0.1:3030`. A PoC autentica com ADMIN_USERNAME/ADMIN_PASSWORD, faz upload e play via REST; não cria outra conexão de voz. O arquivo enviado permanece na biblioteca.
4. No cliente oficial, no mesmo canal, abra o compartilhamento do bot. Confirme imagem e som. O diagnóstico `WEBRTC_STREAM_SENDING` indica peer conectado e envio RTP, não confirmação humana de imagem e som.

## Autenticação e ativação

Mesma sessão cookie `sid` ou bearer já aceito pelo backend. Login em `POST /api/auth/login`. Nenhuma rota é pública. `videoEnabled=false` por padrão. A biblioteca local usa somente `videoLocalEnabled=true` (padrão), inclusive para upload, edição, exclusão e thumbnails; para transmitir, ative também `videoEnabled=true` e reinicie o bot. Preferências de vídeo ficam no SQLite; limites/qualidade são defaults tipados e `WEBRTC_*` permanece no ambiente. Veja [configuração](configuration.md). Resolução, FPS e bitrate são aplicados ao FFmpeg.

## Endpoints implementados

- `GET /api/videos?page=1&limit=20`: biblioteca local paginada. Consulta disponível mesmo com `videoEnabled=false`; `videoLocalEnabled` controla uploads e operações da biblioteca.
- `GET /api/videos/queue?page=1&limit=20`: consulta paginada da fila persistida, itens `{ id, video }`.
- `GET /api/videos/history?page=1&limit=20`: consulta paginada do histórico persistido, itens `{ id, video, playedAt, status, requestedBy, error? }`. Não inventa reproduções; sem registros retorna coleção vazia.
- `GET /api/videos/search?provider=local&q=Trailer&page=1&limit=20`: busca literal por título, correspondência exata primeiro. `provider=youtube` pesquisa no YouTube, também aceitando uma URL de vídeo. Retorna o mesmo contrato paginado; `total` conta o conjunto limitado a `VIDEO_SEARCH_LIMIT`, não todos os resultados existentes no YouTube. Cache de metadados por 60 segundos (até 100 consultas). A busca não depende de `videoLocalEnabled`.
- `POST /api/videos/upload`: multipart com um arquivo (`file`), máximo `VIDEO_MAX_UPLOAD_SIZE_MB`, resposta 200 com VideoItem. Original preservado, sem transcodificação completa; FFprobe valida container e stream, FFmpeg gera um JPEG. MP4/MOV/MKV/WebM/AVI; MIME correspondente ou `application/octet-stream`. Não envie JSON/base64. Escrita direta no disco, quota e espaço livre monitorados. Um upload por vez (409 se ocupado).
- `GET /api/videos/:id`: VideoItem; UUID válido obrigatório.
- `PATCH /api/videos/:id`: JSON `{ "title": "Novo nome", "description": "Texto" }`; campos opcionais, título 1–200 caracteres, descrição até 5000.
- `DELETE /api/videos/:id`: `{ "ok": true }`; remove original, thumbnail e cadastro.
- `GET /api/videos/:id/thumbnail`: JPEG autenticado.
- `GET /api/videos/player`: status real, `available` conforme videoEnabled, `viewers` conectado por ICE e `seekable: true` durante uma transmissão de arquivo local ou vídeo gravado do YouTube (`false` quando parado). Não alega recepção no cliente oficial.
- `POST /api/videos/player/play`: JSON `{ "provider": "local", "videoId": "UUID" }` (provider local padrão) ou `{ "provider": "youtube", "sourceUrl": "https://www.youtube.com/watch?v=VIDEO_ID" }`; publica e retorna status. 503 se videoEnabled=false; 409 se bot desconectado/driver antigo ou áudio ativo; erros de capacidade/negociação são retornados sem alegar sucesso.
- `POST /api/videos/player/stop`, `/pause`, `/resume`: controla a transmissão corrente; pause/resume inválidos retornam 409.

- `POST /api/videos/player/seek`: JSON `{ "position": 30.5 }` em segundos, finito, `0 <= position <= duration` (no fim exato, encerra a transmissão). Responde 200 com status atualizado; 400 para posição inválida e 409 sem vídeo/controle em andamento. Funciona também antes do primeiro espectador e durante pausa, mantendo o estado pausado.
- `POST /api/videos/player/volume`: JSON `{ "volume": 50 }`, inteiro de 0 a 100; zero silencia o áudio Opus. Responde 200 com status; 400 para valor inválido e 409 durante outro controle. Sem vídeo, define o volume da próxima reprodução.

Seek reinicia somente o processo FFmpeg na posição solicitada; mantêm a publicação e os peers WebRTC. Sequência, SSRC, timestamps RTP e o PictureID VP8 preservam continuidade entre processos. O FFmpeg reinicia o PictureID em zero a cada processo; o backend o reescreve por quadro, mantendo o mesmo identificador em todos os fragmentos e respeitando o wrap de 7/15 bits ([RFC 7741](https://www.rfc-editor.org/rfc/rfc7741.html#section-4.2)). Um teste de integração avança de 0 para 4 segundos e volta para 1 segundo usando o método real de seek, FFmpeg e os mesmos peers WebRTC, verificando áudio recebido e decodificação dos quadros VP8. Pode haver uma breve interrupção de mídia no seek, especialmente ao renovar fontes do YouTube; não requer reconexão do espectador. `video:state` atualiza o status e seek também emite `video:progress`. Volume é aplicado em tempo real no PCM estéreo antes da codificação Opus, reutilizando o ganho de áudio existente. Não reinicia FFmpeg, não resolve novas URLs e não reabre conexões com o YouTube, inclusive ao silenciar ou restaurar o som.

### YouTube progressivo

`videoYoutubeEnabled=true` habilita busca/resolução; reprodução também exige `videoEnabled=true` e bot conectado. O backend reutiliza o executor yt-dlp da música com timeout/cancelamento próprios do vídeo, sem alterar os limites de música. Só aceita HTTPS em hosts YouTube conhecidos, canonicaliza o ID, rejeita credenciais/URLs arbitrárias e encaminha ao FFmpeg somente fontes HTTPS de `*.googlevideo.com`. Sem playlists, lives, DRM, cookies ou tentativa de contornar restrições.

Vídeo e áudio podem ter URLs separadas. FFmpeg lê ambas progressivamente, limita a resolução de entrada e converte o vídeo para VP8 e entrega PCM estéreo em 48 kHz por pipe; o encoder Opus existente aplica o volume atual e produz RTP de áudio em quadros de 20 ms, com buffers limitados e backpressure. Não salva nem baixa o vídeo completo. URLs assinadas nunca integram VideoItem, REST ou WebSocket; somente a URL pública `sourceUrl` é exposta. Fontes são renovadas ao fazer seek e, uma única vez, se o processo remoto falhar; não há loop infinito de reconexão.

Referências de implementação: [seleção de formatos yt-dlp](https://github.com/yt-dlp/yt-dlp#format-selection), [protocolos FFmpeg](https://ffmpeg.org/ffmpeg-protocols.html#http) e [seek FFmpeg](https://ffmpeg.org/ffmpeg.html#Main-options).

Validação adicional: streaming real do vídeo público Big Buck Bunny (`aqz-KE-bpKQ`), com fontes separadas e pacotes VP8/Opus recebidos, sem download completo. Testes automatizados decodificam Opus para verificar silêncio com volume zero e para comprovar que seek avança à parte correta do áudio. A confirmação no cliente oficial TS6 permanece uma etapa do ambiente real.

VideoItem: `{ id, provider: "local" | "youtube", sourceUrl?, title, description, thumbnailUrl, duration, width, height, fps, sizeBytes, createdAt }`. Duração em segundos. Não retorna caminhos internos, credenciais ou URLs de fontes temporárias.

Listas: `{ data: VideoItem[], meta: { page, limit, total, totalPages, hasNextPage, hasPreviousPage } }`. Padrão 20, máximo 100; parâmetros inválidos retornam 400. Página excedente retorna lista vazia com total correto.

Erros: `{ "error": "mensagem" }`. 400 validação/conteúdo inválido; 401 não autenticado; 404 vídeo ausente; 409 upload em andamento; 413 limite de arquivo/quota; 422 vídeo ao vivo/DRM/fonte não suportada; 502 falha ao acessar o YouTube; 503 biblioteca ou transmissão desativada; 507 disco insuficiente. Ferramentas FFmpeg/FFprobe são obrigatórias; YouTube também exige yt-dlp atualizado.

## Eventos e persistência

`video:library:updated` com `{ id }` é publicado após upload, edição e exclusão pelo WebSocket autenticado existente. Não são emitidos eventos started/progress/ended para uma transmissão inexistente.

Migration aditiva `004_video_library.sql`: tabela `videos`, metadados e referências aos arquivos; sem binários no SQLite. Armazenamento local em `apps/server/data/videos` e `apps/server/data/video-thumbnails`, montado no container em `/app/apps/server/data`. Índice por título. A rede e portas existentes são preservadas. Nginx só amplia o limite em `/api/videos/upload` e desliga buffering dessa requisição, não dos uploads de áudio.

## Fila e reprodução sequencial

Todas as rotas usam a autenticação existente. REST e `playvideo` compartilham `VideoPlaybackService`.

- `POST /api/videos/queue`: mesmo corpo de `/player/play`. Retorna `{ id, video }`. Se não há vídeo, o bot está conectado com o driver correto e não há áudio ativo, inicia automaticamente; caso contrário, persiste na fila para execução posterior. A fila tem limite de 1000 itens (409 quando cheia).
- `PATCH /api/videos/queue/reorder`: `{ "ids": ["UUID", "UUID"] }`, lista completa dos identificadores atuais, sem duplicatas. Retorna `{ "ok": true }`. Fila alterada desde a leitura ou itens ausentes retornam 409, preservando a ordem existente.
- `DELETE /api/videos/queue/:id` e `DELETE /api/videos/queue`: removem um item ou limpam a fila, retornando `{ "ok": true }`.
- `POST /api/videos/player/next`: encerra o atual e publica o próximo. Fila vazia encerra o atual. Com fila e bot indisponível retorna 409 sem consumir o próximo.
- `POST /api/videos/player/previous`: retorna ao vídeo anterior e recoloca o atual no início da fila; 409 se não há anterior.
- `POST /api/videos/player/repeat`: `{ "repeat": "off" | "one" | "all" }`; sem corpo, alterna o modo. Retorna status com `repeat`; preferência persistida no SQLite. `one` repete o atual no término natural e `all` o recoloca ao fim da fila. Avanço manual ignora repetição do item atual.
- `POST /api/videos/player/shuffle`: embaralha somente os itens aguardando e retorna `{ "ok": true }`.

Término natural avança automaticamente após encerrar processos e peers anteriores. Stop não inicia o próximo. Metadados de autoria acompanham o item, inclusive após reinicialização da fila. Nome local exato tem prioridade no comando; URL usa o YouTube. Falhas reais de publicação são registradas no histórico e retornadas ao solicitante.

O volume é compartilhado com a música: usa `musicVolume` persistido, mesma escala inteira de 0 a 100 e mesmo ganho PCM. Ajustar por qualquer uma das APIs atualiza a outra, inclusive durante a transmissão, sem reiniciar FFmpeg ou renovar fontes YouTube. A política de exclusividade de áudio/vídeo continua em vigor.

O histórico de vídeo é registrado também no [histórico de atividades](history-api.md). `history.updated` informa alterações; `video:queue` atualiza a fila, e `video:state` inclui o modo de repetição.

Prefetch de vídeo e codec passthrough continuam pendentes; usa VP8/Opus com transcodificação em tempo real e dois threads de vídeo. Consumo no Raspberry Pi e múltiplos espectadores ainda precisam de medição.

## Integração das consultas de vídeo

Migration `005_video_collections.sql` cria `video_queue` e `video_history`. As consultas usam `LIMIT/OFFSET` e total em transação; fila ordenada por `position ASC, id ASC`, histórico por `played_at DESC, id DESC`. Snapshots de VideoItem mantêm o contrato público. As mutações e a reprodução sequencial são implementadas pelo serviço descrito acima. O cliente web preserva erros JSON explícitos da API de vídeo, incluindo 501/503, sem substituir por mock; fallback de desenvolvimento continua disponível para indisponibilidade de rede. O adapter converte o estado do player para lowercase e fornece `repeat: off` quando omitido pelo backend.

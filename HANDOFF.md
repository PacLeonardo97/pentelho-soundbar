# Handoff do SoundBot para continuidade do vídeo

Data: 30/11/2026. Repositório: `/Users/pacheco/Desktop/frontend-soundbar-pentelho`. Referência atual: `cc614cf` (`video no backend funcionando perfeitamente`); a árvore estava limpa ao iniciar este handoff.

O pedido ativo é fazer o Play de vídeos locais transmitir imagem e áudio pelo compartilhamento nativo do TS6. O bloqueio fixo foi substituído por HoneyBBQ Streams, werift e FFmpeg; um teste local confirmou áudio e vídeo por WebRTC/SRTP, mas esta sessão ainda não confirmou imagem e som no cliente oficial. O usuário pediu este handoff para outros agentes assumirem; não continuar alterando código antes de reler o estado atual.

## Instruções e limites

- Ler `AGENTS.md`. As instruções históricas de editar apenas web foram explicitamente ampliadas pelo usuário para estas tarefas de backend. Pode alterar backend; no frontend, preservar a interface feita pelo Figma e alterar somente a integração quando necessário.
- Não reescrever história publicada nem fazer force push: projeto integrado ao Lovable. Não modificar arquivos gerados ou migrations de Supabase/Drizzle. SQLite do backend tem migrations próprias autorizadas.
- Rodar `npm run lint` na raiz e concluir sem erros/warnings. Não reduzir regras; exceções de segurança pontuais têm comentários justificados. Rodar typecheck/testes pertinentes.
- GET de listas usa paginação compartilhada: `page=1`, `limit=20`, máximo 100, `{data,meta:{page,limit,total,totalPages,hasNextPage,hasPreviousPage}}`. Implementação: `shared/pagination-handler.ts` e tipos em `@soundbot/shared`.
- Preservar rede Docker, ZeroTier, identidade do bot, configurações de voz, SQLite e funcionalidades de música/soundboard. Não expor portas nem colocar segredos em arquivos versionados.
- Há mudanças concorrentes do usuário/Figma durante o trabalho. Não reverter alterações sem verificar autoria; o último commit incorporou o trabalho. Não considerar o título do commit prova de recepção no cliente oficial.

## Implementação atual de vídeo

- `apps/server/src/modules/teamspeak/honey-voice-client.ts`: adapter dos contratos usados pelo bot para HoneyBBQ. Reutiliza o conteúdo de `data/identity/bot.json`; teste verifica compatibilidade de serialização. Traduz view/diretório e mensagens para os contratos antigos.
- `modules/teamspeak/teamspeak.ts`: com `VIDEO_ENABLED=true`, cria **uma única conexão** HoneyBBQ; sem vídeo, mantém o SDK legado. `streamClient` expõe o cliente HoneyBBQ para Streams. Movimentação e respostas usam comandos escapados; voz permanece Opus Music.
- `modules/video/services/video-stream-service.ts`: publicação real via `Streams.publish`, autorização de espectadores do mesmo canal, um peer werift por espectador (até oito), negociação SDP e ICE, FFmpeg iniciado quando o primeiro espectador conecta. Estados, espectadores e progresso RTP são enviados no WebSocket. Cancelamento usa geração e AbortController. Pause/resume/stop implementados.
- `modules/video/services/video-rtp-source.ts`: FFmpeg headless lê arquivo local e envia RTP VP8/Opus a sockets de loopback, que alimentam tracks werift. Usa ritmo real, dois threads de vídeo, bitrate/FPS/resolução configurados. Vídeo sem áudio recebe silêncio. Encerramento idempotente de sockets/processo.
- `modules/audio/playback.ts`: `mediaLock` impede reprodução simultânea de música/soundboard e vídeo; retorna 409 em vez de interromper silenciosamente. Para voz HoneyBBQ, encoder usa 128 kbps CBR para respeitar limite de 484 bytes por frame.
- `modules/video/index.ts`: GET player e POST play/stop/pause/resume ligados ao serviço real. Play aceita `{provider:"local",videoId:"UUID"}`. O módulo retorna o serviço à composição em `app.ts`.
- `modules/teamspeak/chat-handler.ts`: `playvideo <nome>` recebe callback do mesmo serviço. Busca local exata priorizada; YouTube retorna indisponibilidade explícita. Help atualizado.
- `app.ts`: injeta callback de chat e registra logs estruturados de vídeo, exceto progress; eventos seguem pelo hub existente. Erros de armazenamento são sanitizados nas rotas de vídeo.
- Dependências adicionadas: `@honeybbq/teamspeak` (resolvido beta.32) e `werift` (0.29.1), com lockfile. Não removido o SDK legado.

## Biblioteca e integração existentes

- Upload direto para disco, FFprobe valida conteúdo, FFmpeg gera thumbnail; original preservado. CRUD, busca local e paginação funcionam. Migration `004_video_library.sql`.
- `VIDEO_LOCAL_ENABLED=true` controla uploads/edições/thumbnails, independentemente de `VIDEO_ENABLED`. Diretórios são inicializados quando a biblioteca local está ativa. Esse ajuste corrigiu 503 no upload.
- GET `/api/videos`, `/api/videos/history` e `/api/videos/queue` retornam coleções reais paginadas, sem fabricar histórico. Migration `005_video_collections.sql` cria fila/histórico; ainda não há mutações funcionais da fila nem gravação de histórico pela reprodução.
- `apps/web/src/lib/api.ts`: erros JSON explícitos da API de vídeo (inclusive 501/503) não viram mocks. Fallback de desenvolvimento continua para falha de rede.
- `apps/web/src/lib/video-api.ts`: normaliza estados do player para lowercase e fornece repeat `off` quando ausente. Eventos `video:state` do backend já usam lowercase; REST usa estado interno uppercase. Progress inclui `videoId`, `position`, `duration`.
- `docs/video-api.md` é a documentação de contrato e limitações atualizada. Ler antes de alterar endpoints.

## Evidências e verificações

- Identidade do SDK legado foi importada por `parseIdentity(...).export()` sem alteração.
- `tests/video-webrtc.test.ts`: FFmpeg real gera mídia de MP4 e dois peers werift reais recebem áudio Opus e vídeo VP8 por SRTP em sockets locais. Não usa servidor TeamSpeak nem cliente oficial.
- Última suíte completa: **39 testes passaram**. Inclui upload HTTP com transmissão desativada, paginação, áudio, pré-buffer, autenticação, Query, identidade e WebRTC.
- Lint sem warnings, format:check, typecheck de todos os workspaces e builds passaram durante a implementação. Após pequenos ajustes finais de logs e close idempotente, lint e typecheck do servidor passaram; repetir os gates finais no novo estado antes de nova entrega.
- `docker compose build teamspeak-soundbot-server` passou em ARM64 com os novos SDKs. A imagem foi compilada antes dos últimos pequenos ajustes de logging/close; reconstruir se for executar o estado exato atual. AMD64 não validado nesta sessão.
- Não foi executada publicação no servidor real nesta sessão para evitar criar conexão duplicada sem espectador. Nenhum sucesso no cliente oficial foi simulado.

## Próximos passos prioritários

1. Conferir `git status`, commit e código atual, pois outros agentes/usuário podem ter avançado desde esta captura.
2. Confirmar com o usuário se o teste é no Mac ou Raspberry e se pode abrir o compartilhamento no cliente oficial, no mesmo canal. Essa pergunta foi enviada durante a implementação e não recebeu resposta antes do pedido de handoff.
3. `VIDEO_ENABLED=true` já apareceu na leitura pontual do `.env` local; não copiar nem imprimir os demais valores. Reiniciar/reconstruir backend para selecionar o adapter HoneyBBQ. O flag é lido no startup; salvar `.env` pode não reiniciar o processo.
4. Conectar o bot, parar música/soundboard, subir um MP4 local e usar Play. Verificar `video:published`, `video:viewers`, `video:state`, `video:started`, `video:firstAudio`, `video:progress` e erros nos logs. Sem espectador conectado, permanecer CONNECTING é esperado; FFmpeg só começa após ICE conectado.
5. Abrir a transmissão no cliente oficial e confirmar vídeo **e** áudio, sincronização, pausa/retomada, stop e desconexão. Só então afirmar interoperação TS6 validada.
6. Em Docker, candidatos privados de container podem não alcançar o espectador. Configurar/testar `WEBRTC_STUN_URL`/TURN conforme a rede, sem abrir portas automaticamente. O sucesso entre peers locais não prova ICE externo.
7. Reexecutar `npm run lint`, `npm run format:check`, `npm run typecheck`, `npm run build` e `npm test -w @soundbot/server` (HTTP/SSH/WebRTC exigem sockets locais; sandbox anteriormente precisou de escalonamento). Verificar imagem ARM64/Raspberry e medir CPU/latência antes de aumentar qualidade/espectadores.

## PoC executável pelo backend

Com backend já iniciado e env carregado, na raiz:

```sh
node --env-file=.env --import tsx apps/server/src/modules/video/poc.ts /caminho/local.mp4
```

O script usa a API HTTP existente (padrão localhost:3030; `VIDEO_POC_API_URL` opcional), autentica com env ADMIN_USERNAME/ADMIN_PASSWORD, envia MP4 com `openAsBlob`, publica e aguarda espectador. Não cria outro bot. `WEBRTC_STREAM_SENDING` significa peer conectado e RTP enviado, **não confirmação humana de imagem/som**. O MP4 enviado fica na biblioteca. Em falha/timeout tenta parar o player.

## Pontos a revisar e funcionalidades pendentes

- Garantir testes específicos da sinalização TeamSpeak real, permissões/capability `STREAM_P2P` e cliente oficial: a PoC antiga apenas detectava incompatibilidade de APIs; o adapter novo resolveu esse encaixe, mas ainda depende de validação de ponta a ponta.
- Rever timeout e cleanup de peers que nunca concluem SDP/ICE; podem ocupar slots enquanto aguardam. Confirmar cancelamento durante publish/FFprobe/abertura de sockets e limites de duração do processo.
- Confirmar sincronização A/V e comportamento após perda de rede, reconexão, mudança de canal e múltiplos espectadores. Testes existentes comprovam recepção de pacotes, não qualidade perceptual.
- YouTube de vídeo, seek, volume dinâmico, mutações da fila, gravação de histórico de reprodução e prefetch de vídeo ainda pendentes. A interface pode mostrar controles dessas funções; não responder sucesso fictício.
- `playvideo` utiliza o serviço de Play, mas não foi validado em chat real com o novo SDK nesta sessão. Testar também música/soundboard usando a conexão HoneyBBQ para confirmar preservação das funções antigas.
- Existem artefatos de dados em commits recentes: não apagar ou versionar mais arquivos de mídia/SQLite automaticamente. Conferir `git ls-files`/ignores antes de preparar commits e nunca incluir `.env` ou identidade privada.

## Referências de protocolo

- https://honeybbq.github.io/teamspeak-js/docs/streams/
- https://honeybbq.github.io/teamspeak-js/docs/guide/
- https://github.com/shinyoshiaki/werift-webrtc

Streams é experimental: servidor deve anunciar `STREAM_P2P`; publicador produz offer por espectador e troca SDP/ICE. A documentação relata que o cliente oficial requer seção de áudio na oferta, inclusive sem soundtrack, e recomenda restringir codecs para não exceder o limite da sinalização. O servidor não aplica sozinho as restrições de audiência; autorização deve permanecer no publicador.

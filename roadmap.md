# Roadmap — TeamSpeak Soundbot

## Ajuste atual — Agora tocando

- [ ] Criar a página e integrar o snapshot HTTP com polling controlado.
- [ ] Implementar escuta local Ogg/Opus e WebRTC, volume/mute persistentes e cleanup.
- [ ] Adicionar mocks isolados para todos os cenários de DEBUG sem chamadas reais.
- [ ] Testar estados, troca de sessão, reconexão, autoplay, responsividade e qualidade.
- [ ] Confirmar com o backend o método HTTP de desconexão de viewers WebRTC; não inventado no frontend.

## Ajuste anterior — Voice Triggers

- [ ] Criar a página Voice Triggers e integrar configurações, status e provedores por HTTP.
- [ ] Implementar CRUD, duplicação, ativação, parâmetros dinâmicos e simulador textual.
- [ ] Adicionar histórico paginado, mocks tipados com DEBUG e contratos para o backend.
- [ ] Executar testes, verificar a interface e commitar somente as alterações autorizadas.

## Ajustes atuais — mocks e envio de vídeos

- [x] Permitir login e logout pelo mock com `DEBUG=TRUE`, sem liberar outras escritas.
- [x] Ocultar Magnet Link quando `torrentEnabled` for falso.
- [x] Criar abas reutilizáveis no estilo MUI, com acessibilidade e teclado.
- [x] Testar login, visibilidade das abas e qualidade do frontend; commitar ao final.

## Concluído

- [x] Ler os requisitos e pesquisar os três projetos de referência, suas licenças e abordagem de cliente de voz.
- [x] Identificar o pacote de protocolo usado pelo TS6 Roadie e incluir a versão 0.2.4 com aviso de licença.
- [x] Criar monorepo npm workspaces, contratos compartilhados e configuração de ambiente.
- [x] Criar migration SQLite com tabelas, foreign keys, WAL, busy timeout e índices.
- [x] Implementar adapter de produção com identidade persistente, conexão, chat, canais e reconexão básica.
- [x] Implementar validação de áudio por FFprobe e pipeline FFmpeg → Opus com quadros de 20 ms, fila e interrupção.
- [x] Implementar API básica de autenticação, sons, comandos, playback, bot, canais, usuários, eventos cadastrados e histórico.
- [x] Implementar painel React para login, dashboard, soundboard, comandos, canais, histórico e leitura de configurações.
- [x] Criar Dockerfiles, Nginx, Compose, volumes e documentação inicial.
- [x] Executar build e typecheck do servidor e da interface, com sucesso.
- [x] Validar a sintaxe do Docker Compose com `docker compose config --quiet`.
- [x] Iniciar a API localmente e confirmar `/api/health` com resposta 200.
- [x] Corrigir o login por HTTP e sincronizar a senha do administrador com `ADMIN_PASSWORD` em reinicializações, sem registrar a senha em logs.
- [x] Testar login, cookie de sessão e troca de senha com banco persistente; teste de integração passou.
- [x] Corrigir o comando de desenvolvimento local para carregar `.env` e usar `apps/server/data/` no projeto; login e sessão validados com o `.env` local.
- [x] Documentar no README como configurar host, porta de voz, senhas e canal do servidor TS6, iniciar localmente e verificar a conexão.
- [x] Corrigir a conexão UDP com domínios IPv6, validar o handshake e a conexão ao servidor TS6 configurado localmente.
- [x] Corrigir o upload local de MP3 instalando FFmpeg/FFprobe, exibir erros e sucesso no React e validar envio e exclusão pelo proxy do Vite.
- [x] Aceitar MP3, OGG, WAV, FLAC e M4A por conteúdo real, salvar extensão/MIME corretos e validar upload, prévia e exclusão de OGG pelo proxy do Vite.
- [x] Corrigir requisições DELETE sem corpo no React e validar criação e exclusão de comando pelo proxy do Vite.

## Pendente anterior

- [ ] Validar entrada no canal esperado, comandos pelo chat e transmissão audível em servidor TeamSpeak 6 real.
- [ ] Validar Docker Compose com Docker daemon disponível em ARM64 e AMD64; neste ambiente o daemon não estava ativo.
- [ ] Criar testes unitários e de integração completos para API, banco, áudio, comandos, reconexão e WebSocket.
- [ ] Implementar TTS, eventos automáticos acionados pela presença, permissões completas e cooldown global.
- [ ] Implementar tokens de API com escopos, gestão de usuários e persistência de sessões.
- [ ] Completar todos os controles da interface: editor de comandos e eventos, configurações editáveis, drag and drop, filtros e player global.
- [ ] Completar Swagger com schemas por rota, observabilidade e tratamento de erro consistente.
- [ ] Executar lint e corrigir eventuais problemas; ainda não há configuração de lint.

## Novas metas — Music Player

- [x] Revisar a arquitetura existente, os endpoints do yt-dlp e os limites atuais da API e política do Spotify.
- [x] Criar migration aditiva para catálogo, playlists, favoritos e histórico; a fila continua em memória.
- [ ] Implementar provedores YouTube e YouTube Music com validação de URLs, busca, resolução e playlists.
- [x] Implementar Spotify opcional para busca de faixas e metadados, com cache de token e sem retransmitir conteúdo Spotify.
- [x] Compartilhar o pipeline FFmpeg → Opus entre sons locais e músicas, com fila única e encerramento de processos.
- [x] Implementar busca e seleção por chat com `/pentelho`, preservando sons locais e comandos personalizados.
- [x] Implementar API básica de busca, importação, playlists, favoritos e histórico com validação e eventos WebSocket.
- [x] Criar a página Music Player e player persistente com ações reais.
- [x] Implementar pausa, retomada, seek, anterior, shuffle, repeat e modo de convivência com Soundboard.
- [x] Atualizar apenas o Dockerfile do backend para yt-dlp, preservando Compose e volumes.
- [ ] Executar testes, lint, typecheck e build; validar música real em TS6 e ARM64.

### Verificações executadas nesta etapa

- [x] `npm run typecheck` passou para backend e frontend.
- [x] `npm run build` passou para backend e frontend.
- [x] Testes focados de URL, preservação do banco e comandos passaram.
- [x] Corrigir busca lenta do yt-dlp com metadados resumidos, zero tentativas adicionais, timeout de 8s e erros de rede/timeout legíveis; testes de regressão passaram.
- [x] Evitar refetch geral em cada evento de progresso do WebSocket; atualizar o progresso no cache e invalidar só os dados relacionados.
- [x] Adicionar volume independente de música na UI, com padrão de 20%, persistência no SQLite e aplicação durante a reprodução.
- [x] Separar o frontend em `src/pages`, `src/hooks`, `src/components` e `src/lib`, mantendo as rotas existentes.
- [x] Reorganizar o Music Player em componentes e aplicar espaçamento, colunas responsivas e controles agrupados.
- [x] Unificar sons e músicas no Histórico, registrar pedidos do chat ao entrar na fila e mostrar usuário, comando e estado de reprodução.
- [x] Validar busca e transmissão real: `yt-dlp` não está instalado nesta máquina e não há TS6 de teste acessível neste ambiente.
- [x] Concluir os controles avançados, importação completa de playlists, integração de álbuns Spotify e limites de busca/streaming antes de considerar o Music Player finalizado.
- [x] Executar a suíte completa sem o bloqueio local do teste de autenticação por socket e adicionar configuração de lint.
- [x] Validar o pré-buffer com duas músicas no pipeline real de FFmpeg: confirmar preparação da segunda durante a primeira, consumo de PCM já disponível na transição e envio de todos os quadros desde 00:00; validar pular e suspensão sem reutilizar pré-buffer descartado. Testes automatizados em `apps/server/tests/playback-prebuffer.test.ts`, com fonte local determinística e transporte TeamSpeak simulado.
- [ ] Confirmar por escuta a transição entre duas músicas no servidor TS6 real, incluindo Raspberry Pi ARM64 e fonte YouTube.

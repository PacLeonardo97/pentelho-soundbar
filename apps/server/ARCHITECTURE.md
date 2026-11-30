# Organização do backend

`main.ts` inicia a aplicação, monitor e servidor HTTP e trata SIGTERM/SIGINT. `app.ts` registra plugins Fastify, rotas, handlers e notificações. `index.ts` mantém compatibilidade com os comandos de execução existentes.

- `config/environment.ts`: configuração de conexão, armazenamento e áudio.
- `infrastructure/database/connection.ts`: conexão SQLite e execução das migrations existentes.
- `modules/auth`: sessão, validação de credenciais e sincronização do administrador.
- `modules/teamspeak`: cliente de voz, resolução de endereço, interpretação de comandos e handler de chat.
- `modules/audio`: transmissão PCM/Opus, controle dos processos, fila e ritmo dos quadros.
- `modules/music/providers`: integrações YouTube, YouTube Music e Spotify.
- `modules/*/repositories`: consultas SQL por domínio e histórico.
- `transports/http`: registro das rotas agrupadas por domínio.
- `transports/websocket`: conexões e distribuição de notificações.
- `shared/application.ts`: validações e operações usadas pelos transportes existentes.

Os registros de transportes recebem um contexto explícito com suas dependências. Os repositories recebem a conexão SQLite. Os arquivos antigos exportam os módulos extraídos para preservar imports externos e testes.

## Verificações

Lint sem erros e sem warnings. As regras continuam habilitadas; acessos de arquivo revisados têm exceções locais com justificativa, e os caminhos de sons são validados contra o diretório de armazenamento. Typecheck de server, web e shared, Prettier, builds server/web e 33 testes passaram. O pipeline de áudio foi separado da transmissão e mantém PCM antecipado em buffer limitado para a próxima faixa. A compilação Docker foi tentada, mas o daemon local não estava disponível.

## Limites atuais

Esta extração ainda não completa a arquitetura solicitada: handlers REST continuam com regras de negócio, o processamento de áudio ainda concentra responsabilidades e usa instâncias compartilhadas, e os repositories de várias rotas ainda retornam statements SQLite. Os providers continuam agrupados em um arquivo. É necessário concluir essas separações antes de considerar satisfeitos todos os critérios arquiteturais.

# Frontend

React + Vite, com contratos HTTP e WebSocket existentes. As classes Tailwind e a composição visual são preservadas.

- `forms/`: campos estáveis do TanStack Form, com subscriptions por campo; os formulários usam Zod e mutations do TanStack Query.
- `features/music/`: pesquisa, favoritos, playlists e ações de reprodução.
- `features/video/`: ações, queries paginadas, pesquisa e upload cancelável separados.
- `lib/query-keys.ts` e `lib/query-options.ts`: chaves canônicas, cache e preservação de dados durante carregamentos em segundo plano.
- `lib/realtime.ts`: uma conexão WebSocket por QueryClient, reconexão com backoff, ressincronização das queries ativas e cleanup.
- `state/playback-timeline.ts`: somente ticks transitórios; entidades e snapshots remotos continuam no TanStack Query. Consumidores de progresso ficam nos controles, sem atualizar listas e formulários.
- `state/feature-ui.ts`: seleção de playlist, descritor de pesquisa e mensagens compartilhadas; não replica coleções remotas.

`useState` permanece para interações locais: abrir modais, drag-over, filtros locais e valores de sliders durante o ajuste. Paginação e filtros de pesquisa de vídeo ficam na URL. Atualizações externas não reinicializam o formulário de canais; resets de edição e criação são explícitos.

Mocks são carregados somente em desenvolvimento, com `DEBUG=true`, para leituras e autenticação quando o backend está indisponível. As demais escritas e uploads não são repetidos contra mocks. Respostas 4xx nunca usam fallback.

Execute na raiz:

```sh
npm run lint
npm run format:check
npm run typecheck
npm run test
npm run test -w @soundbot/web
npm run build
```

O script `test` da raiz executa a suíte do backend; a suíte frontend tem comando próprio, sem alterar os scripts raiz. Seus testes verificam isolamento de progresso, preservação de referências, paginação durante carregamentos, invalidação seletiva, ciclo de vida WebSocket, StrictMode, cancelamento e ausência de replay de mutations. A conferência visual e de interações no navegador é manual.

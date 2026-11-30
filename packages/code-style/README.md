# @soundbot/code-style

Workspace interno, sem compilação, com configurações ESLint Flat Config, Prettier e TypeScript. Os consumidores usam a dependência de desenvolvimento `@soundbot/code-style`.

Exports: `eslint/base`, `eslint/typescript`, `eslint/node`, `eslint/react`, `prettier` e `typescript/{base,node,react}`.

Execute na raiz `npm run lint`, `lint:fix`, `format`, `format:check`, `typecheck`, `test`, `build`, `check` ou `fix`. O lint usa cache em `.cache/eslint`. ESLint e Prettier são executados separadamente. O pre-commit executa ESLint seguido de Prettier somente nos arquivos staged. O prepare é ignorado em produção e CI; os Dockerfiles usam `npm ci --ignore-scripts`.

ESLint 9 é usado por compatibilidade com o conjunto de plugins React. Unicorn 62 e Stylistic 5 têm peers compatíveis com essa versão. Regras de complexidade, `any`, variáveis não utilizadas e segurança de caminhos geram warnings para revisão. A validação type-aware usa tsconfig.eslint.json por aplicação, incluindo testes e vite.config.ts sem alterar o conjunto de arquivos emitidos no build.

As regras de Hooks validam ordem e dependências. As regras do compilador React não são habilitadas: o projeto não usa esse compilador. Caminhos de FFmpeg, yt-dlp e arquivos são variáveis legítimas; alertas de segurança são mantidos para análise, sem desabilitar a regra.

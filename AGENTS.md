<!-- LOVABLE:BEGIN -->

> [!IMPORTANT]
> This project is connected to [Lovable](https://lovable.dev). Avoid rewriting
> published git history — force pushing, or rebasing/amending/squashing commits
> that are already pushed — as it rewrites history on Lovable's side and the
> user will likely lose their project history.
>
> Commits you push to the connected branch sync back to Lovable and show up in
> the editor, so keep the branch in a working state.

## What Lovable manages

Rules outside this block are the project's own. Change the pieces below in
Lovable, not by hand. With the [Lovable MCP](https://mcp.lovable.dev)
connected, `send_message` asks Lovable to do it; otherwise ask the user to
use the editor.

- **Database.** Do not add or edit `supabase/migrations/` or `drizzle/`.
  Ask Lovable to change the schema.
- **Generated files.** Do not edit a file whose header says it is automatically
  generated.
- **AI gateway.** Keep model calls on Lovable's gateway, and keep
  `LOVABLE_API_KEY` out of browser code.
- **Connectors.** Lovable provides native connectors. `list_connectors` shows
  which are enabled; `add_connector` only returns the dashboard link. When a
  connector is enabled, calls go through the connector gateway and need
  `LOVABLE_API_KEY`. When Lovable does not provide one, users can bring their
  own key and store it in Secrets.
- **Secrets.** Lovable manages them. Do not put secret values in the repo.

<!-- LOVABLE:END -->

## Soundbot project

- The real app is the monorepo in apps/ + packages/; edit only apps/web (user rule; backend apps/server is off-limits). Why: user owns backend separately.
- No frontend code at the repo root: all frontend (src, public, vite config) lives in apps/web; root package.json is the npm-workspaces monorepo manifest (user-provided, needed in production); its `dev` script only delegates to dev:web, and apps/web vite config pins port 8080 for the preview.
- apps/web/src/lib/api.ts falls back to apps/web/src/mocks/mockApi.ts when DEBUG=true (apps/web/.env) and the backend fails (network error, 5xx or non-JSON); 4xx backend errors never fall back. Why: develop without backend access.
- apps/web pages live in pages/<name>/index.tsx exporting a component without a "Page" suffix (user rule).
- apps/web styling is Tailwind-only: style.css holds just `@import 'tailwindcss'`; shared look lives in components/ui.tsx (Button, Panel, field classes). No other .css files.

## Verificações obrigatórias

- Após qualquer alteração de código ou configuração, execute `npm run lint` na raiz e corrija erros e warnings antes de concluir. Não reduza a severidade das regras para fazer o lint passar. Exceções pontuais de segurança exigem revisão e justificativa no local.
- Execute também typecheck e testes pertinentes quando houver mudança de contratos, regras de negócio ou persistência.

## Commit e push

- Faça commit e push somente depois de criar testes novos para a alteração, quando aplicável, e confirmar que todos os testes, incluindo os novos, passaram, que `npm run typecheck` passou e que `npm run lint` terminou sem erros nem avisos.
- Todas as mensagens de commit devem ser escritas exclusivamente em inglês.
- Utilize obrigatoriamente o padrão Conventional Commits 1.0.0.
- Utilize o formato `<type>(<scope>): <description>`, sendo o escopo opcional.
- Utilize uma descrição curta, objetiva e específica, preferencialmente com até 72 caracteres.
- Utilize verbos no imperativo, como `add`, `update`, `fix`, `remove`, `implement` e `refactor`.
- Não utilize ponto final na descrição do commit.
- Utilize o corpo do commit para detalhar alterações complexas quando necessário.
- O corpo e os rodapés do commit também devem ser escritos exclusivamente em inglês.
- Cada commit deve representar uma alteração lógica, coesa e independente sempre que possível.
- Não inclua arquivos temporários, credenciais, segredos, dados locais ou artefatos desnecessários nos commits.
- Utilize os seguintes tipos de commit:

| Tipo       | Finalidade                                               |
| ---------- | -------------------------------------------------------- |
| `feat`     | Introdução de novas funcionalidades                      |
| `fix`      | Correção de bugs                                         |
| `docs`     | Alterações na documentação                               |
| `style`    | Formatação sem alteração de comportamento                |
| `refactor` | Reestruturação de código sem alteração funcional         |
| `perf`     | Melhorias de desempenho                                  |
| `test`     | Criação ou atualização de testes                         |
| `build`    | Alterações no build ou nas dependências                  |
| `ci`       | Alterações em pipelines de integração e entrega contínua |
| `chore`    | Manutenção geral do projeto                              |
| `revert`   | Reversão de alterações anteriores                        |

- Para breaking changes, utilize `!` após o tipo ou escopo e documente a alteração no rodapé `BREAKING CHANGE:`.
- Não reescreva históricos compartilhados nem execute force push sem autorização explícita.

Exemplos de mensagens válidas:

```text
feat(soundbar): add YouTube Music playback
feat(video): implement local video streaming
feat(teamspeak): add YouTube video broadcasting
fix(player): handle playback interruption
refactor(backend): improve media processing
test(soundbar): add playback integration tests
docs: update project documentation
chore(deps): update project dependencies
```

## Contrato de paginação de listas

- Todo novo GET que retorna uma lista deve usar paginação. Ao alterar um GET de lista existente, adote o mesmo contrato e atualize seus consumidores, mocks e testes juntos. A migração dos demais GETs existentes deve ser explícita, sem mudar contratos silenciosamente.
- Query: `page` (inteiro positivo, padrão `1`) e `limit` (inteiro de `1` a `100`, padrão `20`). Valores inválidos, fracionários, negativos, arrays e offsets fora do intervalo seguro retornam HTTP `400`.
- Resposta HTTP `200`: `{ "data": [], "meta": { "page": 1, "limit": 20, "total": 0, "totalPages": 0, "hasNextPage": false, "hasPreviousPage": false } }`.
- `total` conta todos os registros correspondentes aos filtros, antes da paginação; `totalPages = Math.ceil(total / limit)`. `hasNextPage = page < totalPages`; `hasPreviousPage = page > 1`.
- Página além da última retorna `data: []` e mantém a página solicitada e o total correto. Coleção vazia tem `totalPages: 0`.
- Use `PaginationHandler` em `apps/server/src/shared/pagination-handler.ts`; tipos `PaginatedResponse<T>` e `PaginationMeta` ficam em `@soundbot/shared`.
- Repositories devem executar contagem e `LIMIT/OFFSET` no banco, com parâmetros vinculados e ordenação determinística. Evite carregar a coleção inteira para depois paginar. Mantenha contagem e itens consistentes, usando transação quando aplicável.
- O histórico `GET /api/history` segue esse contrato; ordena por `played_at DESC, id DESC, kind ASC`. Frontend e mocks devem consumir `data` e `meta`, e invalidar todas as páginas afetadas por eventos WebSocket.

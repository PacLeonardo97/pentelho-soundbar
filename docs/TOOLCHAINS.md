# Toolchains do SoundBot

`mise.toml` é a fonte central das versões. Mise é opcional. A política usa versões
exatas para Node/npm e ferramentas Rust; Python dos scripts aceita >= 3.11 porque
usa `tomllib`. O pin Python é a referência local reproduzível, não a versão do
Python de produção. Dependências npm/Cargo continuam nos lockfiles existentes.
Nenhuma dependência da aplicação foi atualizada nesta padronização.

## Auditoria e decisões (2026-12-09)

| Ferramenta                                         | Estado anterior / ambiente auditado                   | Política padronizada                                                           |
| -------------------------------------------------- | ----------------------------------------------------- | ------------------------------------------------------------------------------ |
| Mise                                               | 2026.11.15 macos-arm64                                | Opcional; mínimo e referência testada 2026.11.15 (`min_version`)               |
| Node.js                                            | Local 24.20.0; CI/Docker `24`; README `24+`           | Exato 24.20.0                                                                  |
| npm                                                | Local e `packageManager` 11.19.0; CI/Docker implícito | Exato 11.19.0, incluído na distribuição Node de referência                     |
| Rust / Cargo                                       | Local/Mise/toolchain 1.100.1; CI/Docker `1.100`       | Exatos 1.100.1; `rust-version` mantém mínimo 1.100                             |
| rustfmt / cargo-fmt                                | 1.11.0, componente Rust                               | Componente de Rust 1.100.1; sem instalação independente                        |
| Clippy                                             | 0.1.100, componente Rust                              | Componente de Rust 1.100.1; sem instalação independente                        |
| cargo-watch                                        | Local 8.5.3, sem declaração                           | Exato 8.5.3; backend oficial `cargo:cargo-watch`                               |
| Python                                             | Local 3.12.14; CI/produção via SO                     | Mise 3.12.14; scripts >= 3.11; runtime segue Debian                            |
| FFmpeg / FFprobe                                   | Local 9.1; Docker via Debian Bookworm                 | Pacote do SO; mesma distribuição para ambos; sem instalação Mise               |
| yt-dlp                                             | Local 2026.11.23; Docker download `latest`            | Ferramenta de mídia do SO/runtime; ver limitações abaixo                       |
| Turbo                                              | Dependência local já adicionada, lock 2.11.14         | Mantida local, via `node_modules/.bin/turbo`; não usar npx com download        |
| TypeScript / Vite / tsx                            | Lock 5.9.3 / 7.3.8 / 4.23.15                          | Mantidos no lockfile npm                                                       |
| ESLint / Prettier                                  | Lock 9.39.5 / 3.10.1                                  | Mantidos no lockfile npm                                                       |
| React, Tailwind, TanStack, Zod, Zustand, plugins   | Workspaces e package-lock.json                        | Dependências locais, sem gerenciamento Mise                                    |
| Make / Bash                                        | macOS GNU Make 3.81 / Bash 3.2; Linux GNU Make/Bash   | Ferramentas do SO; scripts sem arrays associativos, `readlink -f` ou GNU sed   |
| Git / CMake / Clang                                | Local 2.50.1 / 4.5.1 / 23.1.6                         | Ferramentas do SO; compilador Apple também disponível                          |
| C/C++, pkg-config, OpenSSL, libclang, SQLite, Opus | Pacotes do SO usados pelo build/CI Rust               | Pacotes nativos por plataforma, sem duplicação pelo Mise                       |
| Docker / Compose                                   | Cliente 29.7.2, daemon indisponível nesta sessão      | Opcionais para desenvolvimento; necessários somente para containers            |
| Nginx / Debian                                     | Imagens existentes 1.27-alpine / bookworm-slim        | Runtime mantido; sem Mise nas imagens finais                                   |
| Vosk / Piper / eSpeak NG / pip / venv              | Bootstrap de voz e imagem runtime existentes          | Dependências da funcionalidade de voz; não gerenciadas pelo Mise               |
| SSH, ZeroTier, curl, unzip, gosu, wget             | Deploy, downloads e containers existentes             | Mantidos; nenhuma execução de deploy                                           |
| Bun                                                | `bunfig.toml` legado, sem scripts ativos que o exijam | Não instalar; npm é o gerenciador suportado                                    |
| Husky / lint-staged / navegador de testes          | Dependências e scripts existentes                     | Manter ferramentas locais e instalação do navegador conforme testes existentes |

A escolha das versões preserva o ambiente já utilizado e a decisão Rust anterior
registrada no ai-memory. Os valores parciais de CI e Docker eram divergências de
reprodutibilidade, não evidência de outra versão suportada. `Cargo.lock` formato 4
fixa crates; não fixa o compilador. `package-lock.json` formato 3 fixa pacotes,
incluindo Turbo, mas não substitui `engines` e `packageManager`.

## Fluxo recomendado: Mise

Instale Mise conforme a [documentação oficial](https://mise.jdx.dev/installing-mise.html),
por exemplo `brew install mise` no macOS, ou o pacote/binário oficial Linux ARM64.
Não é necessário ativá-lo globalmente para usar o Makefile.

```bash
mise --version        # >= 2026.11.15
mise install          # instalação explícita das ferramentas declaradas
make setup            # npm ci e cargo fetch --locked
make doctor
make                  # frontend + backend, Turbo TUI
```

Instale também os pacotes de mídia e build do sistema. No macOS: Xcode Command
Line Tools e, conforme necessário, `brew install cmake pkg-config openssl ffmpeg yt-dlp`.
No Debian/Ubuntu, consulte os pacotes de desenvolvimento no workflow CI e
`apps/server-rust/Dockerfile`; use os pacotes ARM64 da própria distribuição.
Dependências de voz são descritas no README do backend.

Configure os arquivos `.env` a partir dos exemplos existentes. O launcher do
backend carrega o `.env` da raiz e depois o de `apps/server-rust`, quando presentes.
O arquivo local do backend tem precedência. Nenhum arquivo real é criado ou editado
pelos comandos de diagnóstico. Vite preserva seu fluxo de hot reload.

## Fluxo alternativo: sem Mise

Instale Node 24.20.0 com npm 11.19.0 por seu gerenciador habitual e Rust 1.100.1 com
Cargo e os componentes rustfmt e Clippy. Não é necessário desinstalar outras versões.
Por exemplo, para quem já utiliza Rustup:

```bash
rustup toolchain install 1.100.1 --component rustfmt --component clippy
cargo +1.100.1 install cargo-watch --version 8.5.3 --locked
```

Instale Python >= 3.11 (referência 3.12.14), Bash, Make e as dependências do SO
acima. Se a distribuição Node tiver outro npm, instale explicitamente
`npm install --global npm@11.19.0` no ambiente Node escolhido.

```bash
make check-env
make setup
make doctor
make dev
```

Também funcionam `make dev-backend`, `make dev-frontend`, `npm run dev:web`,
`npm run dev:server` e os comandos npm de lint, formatação, typecheck, testes e build.
`npm run dev` mantém seu comportamento anterior de iniciar somente o frontend.
Para iniciar sem sequer ter npm acessível no PATH, use `make` ou
`bash scripts/toolchain.sh exec node npm run dev:web`; o processo inicial de `npm`
precisa naturalmente de um npm/Node executável para abrir qualquer script npm.

## Resolução e diagnóstico

`scripts/toolchain.sh` depende apenas de Bash e utilitários do SO. Consulta os
literais de `mise.toml`, executa `--version` do candidato no PATH e valida a versão
real, incluindo shims. Não depende de Node, Rust ou Python para resolver ferramentas.

Se o candidato falhar, valida o mínimo do Mise e consulta `mise which --tool` para
uma versão instalada. Não executa `mise exec`, não altera configurações globais e
não instala durante `dev`. Rustup resolve caminhos concretos quando o backend Rust
do Mise retorna proxies. `MISE_AUTO_INSTALL=0`, `MISE_EXEC_AUTO_INSTALL=0` e
`RUSTUP_AUTO_INSTALL=0` são propagados ao processo.

Cada executável aprovado recebe um pequeno wrapper temporário, que executa seu
caminho original absoluto. Isso preserva scripts que dependem de seu próprio caminho,
incluindo npm distribuído pelo Mise. Apenas esses wrappers são adicionados ao PATH:
selecionar Rust não troca Node/npm. Cargo, rustc, rustfmt, cargo-fmt e cargo-clippy são
validados juntos; cargo-watch é exigido somente no desenvolvimento do backend.
O diretório temporário é removido ao terminar. Códigos de saída são preservados e
SIGINT/SIGTERM são encaminhados ao processo filho; o supervisor usa grupos de processos para preservar sinais padrão. No terminal,
o filho recebe o foreground para preservar a TUI; fora dele, sinais são encaminhados
ao grupo do filho. Isso evita a herança de SIGINT ignorado por tarefas assíncronas do Bash.
A execução interativa usa `wait` interrompível, desabilita job control antes de
transferir o foreground e restaura o estado do terminal na saída. Apenas essa
transferência POSIX usa o Python já instalado (>= 3.11); comandos Node/Rust não
interativos continuam sem depender de Python. SIGINT, SIGTERM e SIGHUP são
encaminhados ao grupo isolado do filho, com prazo limitado de encerramento.

```bash
make versions
make doctor
bash scripts/toolchain.sh check node
bash scripts/toolchain.sh exec rust cargo --version
bash scripts/toolchain.sh exec python python3 -B scripts/check-media-boundaries.py --metadata
```

Os diagnósticos das ferramentas gerenciadas mostram versão exigida, encontrada,
provedor (`PATH`, `mise`, `missing`), caminho e status. `PATH` significa o executável
já disponível, podendo ser um shim de qualquer gerenciador. Não identifica quem
instalou o arquivo. Ferramentas do SO e opcionais aparecem separadamente.

Se a versão estiver incompatível, selecione manualmente a versão correta em seu
PATH ou execute `mise install`. Se Mise estiver presente mas a ferramenta não,
a operação falha com a mesma instrução explícita. Use `command -v`, `--version` e
`make doctor` para identificar a origem. Um shim quebrado é incompatível mesmo se
`command -v` o encontrar. `make setup` instala dependências do projeto, não ferramentas.

Turbo usa o binário local com TUI, tarefas persistentes sem cache, ambiente estrito
com `passThroughEnv: ["*"]` somente para `dev`. Assim, PATH, variáveis Rustup/Mise e
configuração do aplicativo chegam aos filhos. Não há variáveis de ambiente gravadas
em configuração nem alteração dos contratos ou regras de negócio.

Comandos `cargo` usados diretamente fora dos launchers continuam suportados com
Rustup por `rust-toolchain.toml`. Para instalações sem Rustup, use o compilador exato
no PATH ou o launcher `exec rust`. Chamadas arbitrárias a executáveis externos não
podem ser interceptadas pelo repositório; os pontos de entrada suportados fazem a
validação. O mesmo vale para invocar diretamente um script Python com um interpretador
antigo: use `exec python` para validar antes de iniciar o interpretador.

## Ciclo de vida da sessão de desenvolvimento

O ambiente local de Code Quality funciona independentemente de containers
e de serviços externos de análise centralizada. Os comandos locais mantêm
as verificações, testes, cobertura, análise estática, auditoria de
dependências e monitoramento de alterações.

O supervisor de desenvolvimento separa o proprietário da sessão do
processo responsável pelo monitoramento. A comunicação usa um pipe POSIX
e o monitor mantém um lock exclusivo durante a execução.

Quando o proprietário termina abruptamente, o monitor detecta EOF no
pipe e solicita o encerramento cooperativo do wrapper. O lock permanece
retido enquanto o supervisor aguarda esse encerramento.

O mecanismo não adiciona dependências externas e preserva a execução
interativa do Turbo TUI.

A recuperação foi validada no macOS ARM64 com workers isolados, incluindo
um descendente em grupo de processos independente. A proteção não garante
recuperação após SIGKILL direto do monitor, morte simultânea dos processos
de supervisão ou encerramento de descendentes arbitrários que escapem
dos mecanismos de limpeza dos launchers.

A análise centralizada oficial será executada exclusivamente para
commits publicados na branch main, após a configuração do CI.

## Manutenção e consistência

Ao adicionar uma ferramenta, primeiro decida se pertence ao SO, às dependências
locais ou ao Mise. Para ferramenta gerenciada, declare versão exata e backend oficial
em `mise.toml`, acrescente sua resolução/grupo e testes isolados. Não use `latest`.

Para atualizar, altere primeiro `mise.toml`; sincronize as declarações nativas exigidas
por cada ecossistema, componentes Rust, imagens e CI. Não transforme o mínimo Rust
em pin nem aumente mínimos sem justificativa. Nenhum mecanismo gera mudanças silenciosas.

```bash
npm run check:toolchains
npm run test:toolchains
npm run test:toolchains:integration # fixtures reais: TUI, cargo-watch e HMR Vite
npm run lint
npm run format:check
npm run typecheck
npm test
npm run build
```

O validador usa `tomllib` e a biblioteca padrão Python, sem dependência adicional.
Confere pins, mínimos, engines, packageManager, lockfile, toolchain/componentes,
imagens de build, CI e propagação de ambiente do Turbo. CI executa o validador e os
testes isolados, incluindo mutação simulada de configuração para detectar divergência.

## Limitações de reprodutibilidade e validação

As toolchains de build estão fixadas; imagens base ainda são tags, sem digest, e
pacotes apt seguem os repositórios da distribuição. O runtime anterior também baixa
yt-dlp de `latest` e instala Vosk/Piper sem lock Python. Estas são lacunas existentes:
fixar versões arbitrárias com base apenas no host de desenvolvimento poderia mudar a
funcionalidade. Uma reprodução bit a bit de toda imagem requer inventário do runtime
implantado, digests multiarch e lock de voz validados no Raspberry Pi; essa mudança
não foi feita nesta tarefa. FFmpeg/Python runtime permanecem pacotes do SO, evitando
substituir suas bibliotecas ABI por instalações independentes do Mise.

A sessão valida macOS ARM64 real e cenários simulados sem remover ferramentas.
Sem daemon Docker, builds de imagem e execução Linux ARM64 precisam do CI/host Linux.
Hot reload real do backend com configuração de produção/TeamSpeak não deve ser
iniciado apenas para testar toolchains: os testes de orquestração usam processos
isolados. Veja o relatório da entrega para resultados e pendências concretos.

## Arquivos da implementação

- Fonte central e execução: `mise.toml`, `Makefile`, `scripts/toolchain.sh`,
  `scripts/dev-backend.sh`.
- Pontos de entrada: `package.json`, `apps/web/package.json`,
  `apps/server-rust/package.json`, `packages/shared/package.json`, `turbo.json`.
- Declarações sincronizadas: metadados `engines` de `package-lock.json`,
  `.github/workflows/ci.yml`, `apps/web/Dockerfile`,
  `apps/web/Dockerfile.dockerignore`, `apps/server-rust/Dockerfile`.
- Validação: `scripts/check-toolchains.py`, `scripts/tests/test_toolchains.py`,
  `scripts/tests/test_toolchain_integration.py`.
- Documentação: `README.md`, `README.soundbot.md`, `apps/server-rust/README.md`,
  `AGENTS.md`, este documento.

As alterações preexistentes em `.gitignore`, lockfile, manifests, Makefile e Turbo
foram preservadas e incorporadas; esta implementação não executou atualização de
pacotes. O contexto frontend Docker admite apenas o manifesto do workspace backend,
sem enviar suas fontes, para manter a descoberta de workspaces no `npm ci`.

## Resultado da validação nesta sessão

- macOS ARM64, Bash 3.2 e Make 3.81: resolução nativa e diagnósticos reais aprovados.
- Testes isolados: 16 casos cobrindo ferramentas nativas, somente Mise, híbrido,
  incompatibilidades individuais, ausência, shims, probes inválidos, Rustup,
  prereleases, código de saída, SIGINT/SIGTERM e limpeza de wrappers.
- Integração real em fixtures: Make padrão + Turbo TUI com dois serviços simultâneos,
  variáveis e Ctrl+C; cargo-watch com alteração de fonte; Vite com HTTP/WebSocket HMR.
  Esses processos não abriram o backend real, não leram seus secrets e não conectaram
  ao TeamSpeak. Os testes de terminal/rede exigiram execução fora do sandbox.
- `npm run typecheck`, `npm test` (23 testes web), `npm run build` e
  `npm run format:check`: aprovados. Consistência de versões e ShellCheck: aprovados.
- Rust: fmt, Clippy com `-D warnings`, check, build release locked e testes completos
  aprovados; 138 testes passaram e 7 permaneceram ignorados conforme as marcações
  preexistentes que exigem serviços externos. Nenhuma marcação de teste foi alterada.
- Fronteiras de mídia e seus 10 testes existentes: aprovados.
- `npm run lint` original: falha em dois arquivos JavaScript de terceiros dentro da
  `.venv` existente (64 erros, 4 warnings). Diagnóstico adicional com
  `npm run lint -- --ignore-pattern '**/.venv/**' --max-warnings=0`: aprovado.
  A configuração de lint não foi alterada e os arquivos de terceiros não foram editados.
- Linux ARM64: testes de resolução e consistência adicionados ao job ARM64 existente;
  execução remota do workflow e builds Docker multiarch não realizados nesta sessão.
  O daemon Docker local estava indisponível.

Não houve commit, push, publicação ou deploy. Não há instalação global ou alteração
em `.env` reais. Para completar a validação externa, executar o CI e os builds Docker
em ambiente com daemon. Para reprodutibilidade integral do runtime, a pendência é
inventariar e aprovar pins/digests dos pacotes de voz e mídia já descritos acima.

## Referências do Mise

- [Configuração e mínimo suportado](https://mise.jdx.dev/configuration.html#min-version)
- [Componentes Rust](https://mise.jdx.dev/lang/rust.html)
- [Backend oficial Cargo](https://mise.jdx.dev/dev-tools/backends/cargo.html)
- [Consulta de executáveis instalados](https://mise.jdx.dev/cli/which.html)

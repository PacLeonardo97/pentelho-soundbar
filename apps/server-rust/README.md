# SoundBot Rust Backend (`apps/server-rust`)

Reescrita do backend do SoundBot em **Rust** (`edition = "2024"`, Rust `1.100.1` via `mise`), mantendo compatibilidade com os contratos HTTP/WebSocket do frontend, banco SQLite existente (`soundbot.sqlite`, migrations `001`–`009`), e suporte a macOS ARM64, Linux ARM64 (Raspberry Pi 5) e Linux AMD64.

## Pré-requisitos

- Rust `1.100.1` (gerenciado pelo `mise.toml` na raiz do repositório)
- Ferramentas externas de mídia no `PATH`: `ffmpeg`, `ffprobe`, `yt-dlp`

## Comandos de Desenvolvimento e Qualidade

```bash
cd apps/server-rust

# Formatação
mise exec -- cargo fmt --all -- --check

# Lint estrito (zero warnings, unsafe_code = deny)
mise exec -- cargo clippy --all-targets --all-features -- -D warnings

# Testes unitários e de integração
mise exec -- cargo test --all-targets --all-features

# Build de produção otimizado
mise exec -- cargo build --release --locked
```

## Execução Local

```bash
cp .env.example .env
mise exec -- cargo run
```

- API HTTP: `http://127.0.0.1:3030`
- Swagger / OpenAPI: `http://127.0.0.1:3030/docs` e `http://127.0.0.1:3030/docs/json`
- WebSocket autenticado: `ws://127.0.0.1:3030/ws`

## Docker (ARM64 / Raspberry Pi 5 & AMD64)

```bash
docker compose -f apps/server-rust/docker-compose.rust.yml up --build -d
```

## Run locally

```bash
cd apps/server-rust && set -a && source .env && set +a && mise exec -- cargo watch -w src -w Cargo.toml -x run
```

## Documentação

- [ARCHITECTURE.md](docs/ARCHITECTURE.md)
- [SECURITY.md](docs/SECURITY.md)
- [MIGRATION_PLAN.md](docs/MIGRATION_PLAN.md)
- [FEATURE_PARITY.md](docs/FEATURE_PARITY.md)
- [TEST_PARITY.md](docs/TEST_PARITY.md)
- [MIGRATION_STATUS.md](docs/MIGRATION_STATUS.md)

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

## Hardware Capabilities Registry

O startup inicializa SQLite e carrega um snapshot completo de capacidades antes dos workers. Somente um banco sem snapshot completo executa a detecção. O estado da aplicação compartilha um snapshot imutável por `Arc`; consultas tipadas não acessam SQLite nem iniciam processos.

Para atualizar após troca de hardware, alteração da exposição de dispositivos no Docker, atualização de drivers, FFmpeg ou migração de máquina:

```bash
cd apps/server-rust
cargo run -- --refresh-capabilities
```

O comando substitui o snapshot em uma transação e continua a inicialização. Uma falha fatal de detecção ou persistência preserva o snapshot anterior. Não há TTL, polling de hardware ou novas variáveis de ambiente. Dependências ausentes e sondagens individuais com falha são resultados válidos da detecção, registrados como indisponíveis/desconhecidos.

A migration local `migrations/010_hardware_capabilities.sql` adiciona a tabela genérica e índices. A entrada reservada `registry.snapshot` registra a conclusão e a contagem, gravadas na mesma transação das capacidades. Ausência do marcador, contagem inconsistente ou versão incompatível exige nova detecção. As migrations TypeScript 001–009 permanecem intactas.

Capacidades incluem plataforma, arquitetura, SIMD nativo, paralelismo disponível, CPU/RAM via procfs ou sysctl, limites de cgroups v1/v2 e ancestrais em montagens convencionais, GPUs DRM ou inventário macOS, permissões de dispositivos DRM, diretórios graváveis, temporários, arquivos esparsos Unix, tamanho de página, sockets TCP IPv4/IPv6 e UDP IPv4, versões/caminhos/configuração de FFmpeg, FFprobe e yt-dlp, inventários FFmpeg e validação sintética de encoders/decoders. Memória livre e espaço livre não são persistidos.

`media.compiled.*` descreve compilação; `media.encoding.<encoder>` e `media.decoding.<decoder>` só são disponíveis após teste operacional. Decoders sem amostra correspondente permanecem desconhecidos. Há testes adicionais de decodificação por CUDA, VAAPI, QSV, VideoToolbox, VDPAU, D3D11 e Vulkan quando compilados e existe uma amostra local do codec. São processos sequenciais, com timeout de cinco segundos por comando, saída limitada a 1 MiB por stream e encerramento/reaping. Não há downloads. A primeira detecção pode demorar conforme o número de codecs compilados.

O vídeo mantém VP8 + Opus e seus parâmetros de resolução/FPS/bitrate. V4L2 VP8 validado pode substituir libvpx em fontes reproduzíveis. Para arquivos locais com codec conhecido via FFprobe, decodificação validada por VideoToolbox/QSV/VAAPI/CUDA pode ser usada com download de frames antes dos filtros de CPU. Falhas reiniciam o processamento em software e bloqueiam os aceleradores envolvidos até encerrar o backend. Esse fallback retoma o segmento na última posição transmitida; fontes em pipe usam software desde o início. Áudio mantém libopus e consulta disponibilidade e threads sem mudar o codec TeamSpeak.

Limitações: detecção detalhada nativa foi implementada para Linux/macOS; Windows usa sondagens portáveis e marca detalhes nativos não implementados como desconhecidos. Memória dedicada/compartilhada de GPU depende dos atributos expostos pelo driver; ausência não implica zero. APIs compute CUDA/OpenCL/Vulkan/Metal, tipo físico de armazenamento e memory mapping permanecem desconhecidos sem validação nativa apropriada. Identificação de GPU/driver não comprova capacidade operacional. cgroups com mounts não convencionais precisam de validação adicional. Mudanças de configuração de diretórios também podem exigir atualização explícita. Aceleração de hardware real precisa de testes no dispositivo alvo; fixtures não certificam drivers.

## Controles de vídeo no backend Rust

Pause, resume, seek e volume nos endpoints existentes afetam o pipeline real. Comandos são serializados e confirmados após aplicação, com erros HTTP para estados/posições inválidos. O WebSocket publica as mudanças sem exigir alterações no frontend.

Pause congela a posição e encerra o segmento FFmpeg. Resume e seek preservam o publisher, os peers, as tracks e a continuidade RTP. A retomada abre um novo segmento na posição selecionada, de forma portátil sem sinais específicos de Unix. Para fontes YouTube em pipe, seek descarta o prefixo decodificado e pode demorar conforme a posição, a rede e a capacidade de decodificação. Não é feita nova detecção de hardware nesses comandos.

Volume é aplicado frame a frame no PCM antes da codificação Opus por um processo FFmpeg dedicado, sem reabrir o vídeo. A posição acompanha os timestamps dos pacotes efetivamente transmitidos. Stop, EOF e falhas encerram e aguardam os processos; pausa/seek não geram novas entradas de histórico nem renegociação WebRTC.

# syntax=docker/dockerfile:1

# ============================================================
# BUILD
# ============================================================

FROM node:24-bookworm-slim AS build

# Dependências necessárias para compilação de módulos nativos
RUN --mount=type=cache,id=build-apt-cache,target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=build-apt-lists,target=/var/lib/apt/lists,sharing=locked \
    rm -f /etc/apt/apt.conf.d/docker-clean \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
        python3 \
        make \
        g++

WORKDIR /app

# Manifestos das dependências
COPY package*.json ./
COPY apps/server/package.json apps/server/package.json
COPY apps/web/package.json apps/web/package.json
COPY packages/shared/package.json packages/shared/package.json
COPY packages/code-style/package.json packages/code-style/package.json
COPY packages/code-style packages/code-style
COPY scripts/prepare-hooks.mjs scripts/prepare-hooks.mjs

# Dependências locais
COPY vendor vendor

# Instalação com cache persistente do NPM
RUN --mount=type=cache,id=npm-cache,target=/root/.npm,sharing=locked \
    npm ci \
        --ignore-scripts \
        --no-audit \
        --no-fund \
        --prefer-offline \
    && npm rebuild better-sqlite3

# Código-fonte
COPY apps/server apps/server
COPY packages/shared packages/shared

# Compilação do backend
RUN npm run build -w @soundbot/server


# ============================================================
# RUNTIME
# ============================================================

FROM node:24-bookworm-slim AS runtime

ARG YTDLP_VERSION=2026.11.23

# Dependências de execução
RUN --mount=type=cache,id=runtime-apt-cache,target=/var/cache/apt,sharing=locked \
    --mount=type=cache,id=runtime-apt-lists,target=/var/lib/apt/lists,sharing=locked \
    rm -f /etc/apt/apt.conf.d/docker-clean \
    && apt-get update \
    && apt-get install -y --no-install-recommends \
        ffmpeg \
        ca-certificates \
        python3 \
        python3-venv \
        gosu

# Ambiente virtual do yt-dlp
RUN python3 -m venv /opt/ytdlp

# Instalação com cache persistente do PIP
RUN --mount=type=cache,id=pip-cache,target=/root/.cache/pip,sharing=locked \
    /opt/ytdlp/bin/pip install \
        --disable-pip-version-check \
        "yt-dlp==${YTDLP_VERSION}"

ENV PATH="/opt/ytdlp/bin:${PATH}"
ENV NODE_ENV=production

WORKDIR /app

# Artefatos compilados
COPY --from=build /app /app

# Diretórios persistentes
RUN mkdir -p \
        /app/data/database \
        /app/data/sounds \
        /app/data/identity \
        /app/data/videos \
        /app/data/video-thumbnails \
    && chown -R node:node /app/data


# ============================================================
# ENTRYPOINT
# ============================================================

# Inicialização dos volumes e correção de permissões
RUN <<'EOF'
cat > /usr/local/bin/soundbot-entrypoint.sh <<'SCRIPT'
#!/bin/sh

set -eu

echo "[SoundBot] Initializing persistent directories..."

mkdir -p \
    /app/data/database \
    /app/data/sounds \
    /app/data/identity \
    /app/data/videos \
    /app/data/video-thumbnails

echo "[SoundBot] Checking persistent directory permissions..."

if [ "$(id -u)" = "0" ]; then
    find /app/data \
        \( ! -user node -o ! -group node \) \
        -exec chown -h node:node {} +

    echo "[SoundBot] Starting application as node user..."

    exec gosu node "$@"
fi

echo "[SoundBot] Starting application..."

exec "$@"
SCRIPT

chmod +x /usr/local/bin/soundbot-entrypoint.sh
EOF

EXPOSE 3030

HEALTHCHECK --interval=30s --timeout=5s \
    CMD node -e "fetch('http://127.0.0.1:3030/api/health').then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"

ENTRYPOINT ["/usr/local/bin/soundbot-entrypoint.sh"]

CMD ["node", "apps/server/dist/index.js"]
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
        g++ \
        cmake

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
    && npm rebuild better-sqlite3 node-datachannel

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
ENV DATA_PATH=/app/apps/server/data

WORKDIR /app

# Artefatos compilados
COPY --from=build /app /app

# Diretórios persistentes e temporário de torrent
RUN mkdir -p \
        /app/apps/server/data/database \
        /app/apps/server/data/sounds \
        /app/apps/server/data/identity \
        /app/apps/server/data/videos \
        /app/apps/server/data/video-thumbnails \
        /tmp/soundbot/torrents \
    && chown -R node:node /app/apps/server/data /tmp/soundbot \
    && chmod 700 /tmp/soundbot /tmp/soundbot/torrents


# ============================================================
# ENTRYPOINT
# ============================================================

# Inicialização do mesmo diretório montado pelo Docker Compose.
COPY --chmod=755 apps/server/docker-entrypoint.sh /usr/local/bin/soundbot-entrypoint.sh

EXPOSE 3030

HEALTHCHECK --interval=30s --timeout=5s \
    CMD node -e "fetch('http://127.0.0.1:3030/api/health').then(r=>process.exit(r.ok?0:1)).catch(()=>process.exit(1))"

ENTRYPOINT ["/usr/local/bin/soundbot-entrypoint.sh"]

CMD ["node", "apps/server/dist/index.js"]
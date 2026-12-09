FROM node:24.20.0-bookworm-slim AS build

ARG TARGETARCH

WORKDIR /app

COPY package*.json ./
COPY mise.toml ./
COPY scripts/toolchain.sh scripts/toolchain.sh
COPY apps/server-rust/package.json apps/server-rust/package.json
COPY apps/web/package.json apps/web/package.json
COPY packages/shared/package.json packages/shared/package.json
COPY packages/code-style/package.json packages/code-style/package.json

RUN --mount=type=cache,id=soundbot-npm-${TARGETARCH},target=/root/.npm,sharing=locked \
    test "$(npm --version)" = "11.19.0" \
    && npm ci --ignore-scripts --no-audit --no-fund \
    && npm rebuild esbuild

COPY packages/code-style packages/code-style
COPY packages/shared packages/shared
COPY scripts/prepare-hooks.mjs scripts/prepare-hooks.mjs
COPY apps/web apps/web

RUN npm run build -w @soundbot/web

FROM nginx:1.27-alpine AS runtime

COPY apps/web/nginx.conf /etc/nginx/conf.d/default.conf

COPY --from=build /app/apps/web/dist /usr/share/nginx/html

EXPOSE 80

HEALTHCHECK --interval=30s --timeout=5s \
    CMD wget -q --spider http://127.0.0.1/ || exit 1

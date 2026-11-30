FROM node:24-bookworm-slim AS build
WORKDIR /app
COPY package*.json ./
COPY apps/server/package.json apps/server/package.json
COPY apps/web/package.json apps/web/package.json
COPY packages/shared/package.json packages/shared/package.json
COPY packages/code-style/package.json packages/code-style/package.json
COPY packages/code-style packages/code-style
COPY scripts/prepare-hooks.mjs scripts/prepare-hooks.mjs
COPY vendor vendor
RUN npm ci --ignore-scripts --no-audit --no-fund
COPY apps/web apps/web
COPY packages/shared packages/shared
RUN npm rebuild esbuild && npm run build -w @soundbot/web
FROM nginx:1.27-alpine
COPY apps/web/nginx.conf /etc/nginx/conf.d/default.conf
COPY --from=build /app/apps/web/dist /usr/share/nginx/html
HEALTHCHECK --interval=30s --timeout=5s CMD wget -q --spider http://127.0.0.1/ || exit 1

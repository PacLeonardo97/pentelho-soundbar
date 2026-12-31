FROM node:24.20.0-bookworm-slim AS build

ARG TARGETARCH
ARG BUILD_GIT_SHA=unknown
ENV BUILD_GIT_SHA=${BUILD_GIT_SHA}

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

RUN npm run build -w @soundbot/web \
    && node -e ' \
      const fs = require("node:fs"); \
      const path = require("node:path"); \
      const dist = "/app/apps/web/dist"; \
      const out = "/app/apps/web/dist-activity"; \
      fs.mkdirSync(path.join(out, "assets"), { recursive: true }); \
      const html = fs.readFileSync(path.join(dist, "activity.html"), "utf8"); \
      fs.writeFileSync(path.join(out, "index.html"), html); \
      if (fs.existsSync(path.join(dist, "version.json"))) { \
        fs.copyFileSync(path.join(dist, "version.json"), path.join(out, "version.json")); \
      } \
      const seen = new Set(); \
      const queue = [...html.matchAll(/(?:src|href)="(\/assets\/[^"]+)"/g)].map((m) => m[1]); \
      while (queue.length > 0) { \
        const rel = queue.pop(); \
        if (seen.has(rel)) continue; \
        seen.add(rel); \
        const src = path.join(dist, rel); \
        const dst = path.join(out, rel); \
        if (!fs.existsSync(src)) continue; \
        fs.mkdirSync(path.dirname(dst), { recursive: true }); \
        fs.copyFileSync(src, dst); \
        if (rel.endsWith(".js")) { \
          const js = fs.readFileSync(src, "utf8"); \
          for (const m of js.matchAll(/["\x27](\.\/[^"\x27]+\.js)["\x27]/g)) { \
            queue.push("/assets/" + m[1].slice(2)); \
          } \
        } \
      } \
    '

FROM nginx:1.30.9-alpine-slim AS runtime
ARG BUILD_GIT_SHA=unknown
LABEL org.opencontainers.image.source="https://github.com/PacLeonardo97/pentelho-soundbar" \
      org.opencontainers.image.revision=${BUILD_GIT_SHA}

COPY apps/web/nginx.conf /etc/nginx/conf.d/default.conf
COPY apps/web/nginx-activity.conf /etc/nginx/conf.d/activity.conf

COPY --from=build /app/apps/web/dist /usr/share/nginx/html
COPY --from=build /app/apps/web/dist-activity /usr/share/nginx/activity

EXPOSE 80 81

HEALTHCHECK --interval=30s --timeout=5s \
    CMD wget -q --spider http://127.0.0.1/ && wget -q --spider http://127.0.0.1:81/ || exit 1
